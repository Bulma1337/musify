//! Updates: looks for new versions, downloads them in the background, and installs them when the
//! user restarts or closes Musify.
//!
//! Views that show it follow the state (`state::follow`): every change is a `touch`.

use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{App, Global};
use musify_core::{io, paths};
use musify_platform::updater::{self, Downloaded, UpdateError};

use super::{AppState as _, background};

const FIRST_CHECK: Duration = Duration::from_secs(15);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Downloading {
        version: String,
        notes: Option<String>,
        /// 0…1; `None` while the size is not known.
        progress: Option<f32>,
    },
    /// Downloaded; installed on restart or when the app closes.
    Ready {
        version: String,
        notes: Option<String>,
    },
    Installing {
        version: String,
    },
    Error(String),
}

#[derive(Default)]
struct Updates {
    status: Status,
    pending: Option<Downloaded>,
    /// A check or download is running.
    busy: bool,
}

impl Global for Updates {}

/// What the thread that checks and downloads reports.
enum Report {
    Found {
        version: String,
        notes: Option<String>,
    },
    Progress(Option<f32>),
    Done(Result<Option<Downloaded>, String>),
}

impl Updates {
    /// Whether a check may start now; if so, it has started.
    fn begin(&mut self) -> bool {
        let waiting = matches!(
            self.status,
            Status::Ready { .. } | Status::Installing { .. }
        );
        if self.busy || waiting {
            return false;
        }
        self.busy = true;
        self.status = Status::Checking;
        true
    }

    /// `manual`: the user asked, so a failure is shown; background checks fail quietly.
    fn apply(&mut self, report: Report, manual: bool) {
        match report {
            Report::Found { version, notes } => {
                self.status = Status::Downloading {
                    version,
                    notes,
                    progress: Some(0.),
                };
            }
            Report::Progress(now) => {
                if let Status::Downloading { progress, .. } = &mut self.status {
                    *progress = now;
                }
            }
            Report::Done(result) => {
                self.busy = false;
                self.status = match result {
                    Ok(None) => Status::UpToDate,
                    Ok(Some(downloaded)) => {
                        let notes = match &self.status {
                            Status::Downloading { notes, .. } => notes.clone(),
                            _ => None,
                        };
                        let version = downloaded.version.clone();
                        self.pending = Some(downloaded);
                        Status::Ready { version, notes }
                    }
                    Err(message) if manual => Status::Error(message),
                    Err(_) => Status::Idle,
                };
            }
        }
    }
}

/// Where the update is.
pub fn status(cx: &App) -> &Status {
    static IDLE: Status = Status::Idle;
    cx.try_global::<Updates>()
        .map_or(&IDLE, |updates| &updates.status)
}

/// Progress in whole percent.
pub fn percent(progress: f32) -> u32 {
    (progress.clamp(0., 1.) * 100.).round() as u32
}

/// Starts looking, shortly after the start and then every few hours.
pub fn start(cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut pause = FIRST_CHECK;
        loop {
            cx.background_executor().timer(pause).await;
            pause = CHECK_EVERY;
            cx.update(|cx| {
                if cx.settings().auto_update {
                    check(false, cx);
                }
            });
        }
    })
    .detach();
}

/// Looks for a new version and downloads it. Does nothing while that runs already or one waits to
/// be installed.
pub fn check(manual: bool, cx: &mut App) {
    if !cx.default_global::<Updates>().begin() {
        return;
    }
    cx.touch();
    let (sender, mut reports) = unbounded();
    io::run(move || {
        let result = fetch(&sender).map_err(|error| {
            log::warn!("update: {error}");
            error.to_string()
        });
        let _ = sender.unbounded_send(Report::Done(result));
    });
    cx.spawn(async move |cx| {
        while let Some(report) = reports.next().await {
            cx.update(|cx| {
                cx.default_global::<Updates>().apply(report, manual);
                cx.touch();
            });
        }
    })
    .detach();
}

/// Checks and downloads. Blocks.
fn fetch(reports: &UnboundedSender<Report>) -> Result<Option<Downloaded>, UpdateError> {
    let Some(update) = updater::check(env!("CARGO_PKG_VERSION"))? else {
        return Ok(None);
    };
    let _ = reports.unbounded_send(Report::Found {
        version: update.version.clone(),
        notes: update.notes.clone(),
    });
    let folder = paths::cache_dir().join("updates");
    let mut shown = Some(0);
    updater::download(&update, &folder, |progress| {
        // Every piece of the file reports; only a new percent is worth drawing.
        let now = progress.map(percent);
        if now != shown {
            shown = now;
            let _ = reports.unbounded_send(Report::Progress(progress));
        }
    })
    .map(Some)
}

/// Installs the downloaded update now: the installer waits for Musify to close and starts the new
/// version.
pub fn install(cx: &mut App) {
    let updates = cx.default_global::<Updates>();
    let Status::Ready { version, .. } = &updates.status else {
        return;
    };
    let version = version.clone();
    let Some(downloaded) = updates.pending.clone() else {
        return;
    };
    updates.status = Status::Installing { version };
    cx.touch();
    background(
        cx,
        move || updater::install(&downloaded, true).map_err(|error| error.to_string()),
        |result, cx| match result {
            Ok(()) => cx.quit(),
            Err(message) => {
                log::warn!("update: {message}");
                cx.default_global::<Updates>().status = Status::Error(message);
                cx.touch();
            }
        },
    );
}

/// For when the app closes: what starts the installer of a waiting update. Run it after everything
/// is saved, right before the app exits.
pub fn install_on_close(cx: &mut App) -> Option<impl FnOnce() + use<>> {
    let updates = cx.default_global::<Updates>();
    // Not while the restart button installs it already.
    if !matches!(updates.status, Status::Ready { .. }) {
        return None;
    }
    let downloaded = updates.pending.take()?;
    Some(move || {
        // The user closed Musify: it must not come back by itself.
        if let Err(error) = updater::install(&downloaded, false) {
            log::warn!("update: {error}");
        }
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn found(updates: &mut Updates) {
        updates.apply(
            Report::Found {
                version: "9.0.0".into(),
                notes: Some("New".into()),
            },
            false,
        );
    }

    #[test]
    fn a_download_ends_ready_and_stops_further_checks() {
        let mut updates = Updates::default();
        assert!(updates.begin());
        assert!(!updates.begin(), "already running");
        found(&mut updates);
        updates.apply(Report::Progress(None), false);
        assert!(matches!(
            updates.status,
            Status::Downloading { progress: None, .. }
        ));
        let downloaded = Downloaded {
            version: "9.0.0".into(),
            installer: PathBuf::from("setup.exe"),
        };
        updates.apply(Report::Done(Ok(Some(downloaded))), false);
        let ready = Status::Ready {
            version: "9.0.0".into(),
            notes: Some("New".into()),
        };
        assert_eq!(updates.status, ready);
        assert!(!updates.begin(), "one waits to be installed");
    }

    #[test]
    fn only_checks_of_the_user_report_failures() {
        let mut updates = Updates::default();
        updates.begin();
        updates.apply(Report::Done(Err("offline".into())), false);
        assert_eq!(updates.status, Status::Idle);
        updates.begin();
        updates.apply(Report::Done(Err("offline".into())), true);
        assert_eq!(updates.status, Status::Error("offline".into()));
        assert!(updates.begin(), "may be tried again");
        updates.apply(Report::Done(Ok(None)), true);
        assert_eq!(updates.status, Status::UpToDate);
    }

    #[test]
    fn progress_is_whole_percent() {
        assert_eq!(percent(0.), 0);
        assert_eq!(percent(0.456), 46);
        assert_eq!(percent(1.5), 100);
    }
}
