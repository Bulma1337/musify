//! Draws the app into picture files, without anybody at the screen, for comparing it with the
//! pictures of version 1.
//!
//! - `musify --gallery <folder> <part>…`: the parts of the design system.
//! - `musify --shots <folder> <shot>…`: pages of the real app, against the local test server. Needs
//!   `MUSIFY_PROFILE`, so that it never touches the user's own data.
//!
//! A shot is `[<name>=]<page>[/<argument>][:<width>x<height>][@<step>…]` with the steps
//! `click:x,y`, `right:x,y`, `hover:x,y`, `scroll:x,y,pixels`, `key:ctrl-k`, `type:text`, `wait:ms`, `volume:0`.
//! Example: `track-menu=album@right:500,527`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyWindowHandle, App, AsyncApp, Entity, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, OperatingSystem, PlatformInput, ScrollDelta,
    ScrollEvent, Window, WindowBounds, WindowOptions, div, point, px, size,
};
use gpui_component::Root;
use image::{GenericImage as _, RgbaImage};
use musify_core::history::PlayRecord;
use musify_core::layout::Layout;
use musify_core::model::{AlbumListOptions, AlbumListType};
use musify_core::player::{ContextKind, PlayContext, Provider};
use musify_core::provider::{LoginInput, ProviderFactory as _};
use musify_core::session::SessionStatus;
use musify_core::subsonic::SubsonicFactory;
use musify_ui::{TypeExt as _, overlay, theme};

use crate::gallery::Gallery;
use crate::shell::Shell;
use crate::state::{self, AppState as _, Route};

const SIZE: (f32, f32) = (1280., 800.);

fn arguments() -> Vec<String> {
    std::env::args().skip(1).collect()
}

pub fn requested() -> bool {
    arguments()
        .first()
        .is_some_and(|flag| flag == "--gallery" || flag == "--shots")
}

pub fn run() {
    let arguments = arguments();
    let [flag, dir, names @ ..] = &arguments[..] else {
        return eprintln!("usage: musify --shots <folder> <shot>…");
    };
    let pages = flag == "--shots";
    if pages && musify_core::paths::identifier() == musify_core::paths::IDENTIFIER {
        return eprintln!("set MUSIFY_PROFILE first: a release build would touch your own data");
    }
    let (dir, names) = (PathBuf::from(dir), names.to_vec());
    std::fs::create_dir_all(&dir).expect("the folder for the pictures");
    gpui_platform::application()
        .with_assets(musify_ui::assets::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            if pages {
                state::start(cx);
                cx.set_language(Some("de"));
                cx.update_layout(|layout| *layout = Layout::default());
            } else {
                theme::init("glut", 1., cx);
            }
            cx.spawn(async move |cx| {
                if pages {
                    draw_pages(&dir, &names, cx).await;
                } else {
                    draw_gallery(&dir, &names, cx).await;
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
}

fn options(cx: &App) -> WindowOptions {
    let size = size(px(SIZE.0), px(SIZE.1));
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size, cx)),
        // The user goes on with something else meanwhile.
        focus: false,
        ..crate::window_options(true, cx)
    }
}

async fn wait(cx: &AsyncApp, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

/// Saves the window, and beside it a picture with the one of version 1 on the left.
fn save(window: &mut Window, dir: &Path, name: &str) {
    let path = dir.join(format!("{name}.png"));
    let image = match window.render_to_image() {
        Ok(image) => image,
        Err(error) => return eprintln!("{name}: {error:#}"),
    };
    if let Err(error) = image.save(&path) {
        return eprintln!("{name}: {error}");
    }
    println!("saved {}", path.display());
    let Ok(old) = image::open(format!(".dev/native/refs/{name}.png")) else {
        return;
    };
    let old = old.to_rgba8();
    let mut both = RgbaImage::new(
        old.width() + 8 + image.width(),
        old.height().max(image.height()),
    );
    let fits =
        both.copy_from(&old, 0, 0).is_ok() && both.copy_from(&image, old.width() + 8, 0).is_ok();
    if fits {
        both.save(dir.join(format!("{name}.both.png"))).ok();
    }
}

// --- The design system -----------------------------------------------------------------------------

struct Parts(Entity<Gallery>);

impl Render for Parts {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p(px(8.))
            .bg(theme::backdrop())
            .text_color(theme::text())
            .font_family(theme::FONT)
            .type_px(14., 21.)
            .child(
                div()
                    .size_full()
                    .rounded(px(8.))
                    .bg(theme::surface())
                    .child(self.0.clone()),
            )
            .child(overlay::layer(cx))
    }
}

async fn draw_gallery(dir: &Path, names: &[String], cx: &mut AsyncApp) {
    let (made, gallery) = futures::channel::oneshot::channel();
    let opened = cx.update(|cx| {
        let options = options(cx);
        cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| Gallery::new(window, cx));
            made.send(view.clone()).ok();
            let parts = cx.new(|_| Parts(view));
            cx.new(|cx| Root::new(parts, window, cx))
        })
    });
    let window = opened.await.expect("a window");
    let gallery = gallery.await.expect("made with the window");
    wait(cx, 600).await;
    for name in names {
        window
            .update(cx, |_, window, cx| {
                musify_ui::close_menu(window, cx);
                gallery.update(cx, |view, cx| view.open(name, window, cx));
            })
            .ok();
        wait(cx, 700).await;
        window
            .update(cx, |_, window, _| save(window, dir, name))
            .ok();
    }
}

// --- The app ---------------------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
struct Shot {
    name: String,
    page: String,
    argument: Option<String>,
    size: (f32, f32),
    steps: Vec<Step>,
}

#[derive(Debug, PartialEq)]
enum Step {
    Click(MouseButton, f32, f32),
    Hover(f32, f32),
    Scroll(f32, f32, f32),
    Key(String),
    Type(String),
    Wait(u64),
    /// Before anything that starts to play.
    Volume(f64),
    /// Prepares the profile for trying the real app: notifications and closing to the tray on,
    /// nothing in Discord.
    Background,
}

impl Shot {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split(['@', '|']);
        let head = parts.next()?;
        let (name, rest) = head.split_once('=').unwrap_or(("", head));
        let (rest, size) = match rest.rsplit_once(':') {
            Some((rest, size)) => {
                let (width, height) = size.split_once('x')?;
                (rest, (width.parse().ok()?, height.parse().ok()?))
            }
            None => (rest, SIZE),
        };
        let (page, argument) = match rest.split_once('/') {
            Some((page, argument)) => (page, Some(argument.to_owned())),
            None => (rest, None),
        };
        Some(Self {
            name: if name.is_empty() { page } else { name }.to_owned(),
            page: page.to_owned(),
            argument,
            size,
            steps: parts.map(Step::parse).collect::<Option<_>>()?,
        })
    }
}

impl Step {
    fn parse(text: &str) -> Option<Self> {
        let (kind, value) = text.split_once(':')?;
        let numbers: Vec<f32> = value.split(',').filter_map(|n| n.parse().ok()).collect();
        Some(match (kind, &numbers[..]) {
            ("click", [x, y]) => Self::Click(MouseButton::Left, *x, *y),
            ("right", [x, y]) => Self::Click(MouseButton::Right, *x, *y),
            ("hover", [x, y]) => Self::Hover(*x, *y),
            ("scroll", [x, y, pixels]) => Self::Scroll(*x, *y, *pixels),
            ("key", _) => Self::Key(value.to_owned()),
            ("type", _) => Self::Type(value.to_owned()),
            ("wait", [ms]) => Self::Wait(*ms as u64),
            ("background", _) => Self::Background,
            ("volume", [volume]) => Self::Volume(f64::from(*volume)),
            _ => return None,
        })
    }

    async fn run(&self, window: AnyWindowHandle, cx: &mut AsyncApp) {
        let send = |inputs: Vec<PlatformInput>, cx: &mut AsyncApp| {
            window
                .update(cx, |_, window, cx| {
                    for input in inputs {
                        window.dispatch_event(input, cx);
                    }
                })
                .ok();
        };
        let hover = |x: f32, y: f32| {
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(x), px(y)),
                pressed_button: None,
                modifiers: Modifiers::default(),
            })
        };
        match self {
            Self::Click(button, x, y) => {
                send(vec![hover(*x, *y)], cx);
                wait(cx, 50).await;
                let (button, position) = (*button, point(px(*x), px(*y)));
                let modifiers = Modifiers::default();
                let down = PlatformInput::MouseDown(MouseDownEvent {
                    button,
                    position,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                });
                let up = PlatformInput::MouseUp(MouseUpEvent {
                    button,
                    position,
                    modifiers,
                    click_count: 1,
                });
                send(vec![down], cx);
                wait(cx, 50).await;
                send(vec![up], cx);
            }
            Self::Hover(x, y) => send(vec![hover(*x, *y)], cx),
            Self::Scroll(x, y, pixels) => {
                send(vec![hover(*x, *y)], cx);
                let event = ScrollEvent {
                    position: point(px(*x), px(*y)),
                    delta: ScrollDelta::Pixels(point(px(0.), px(-pixels))),
                    ..Default::default()
                };
                send(vec![PlatformInput::Scroll(event)], cx);
            }
            Self::Key(key) => {
                let key = Keystroke::parse_with_os(key, OperatingSystem::Windows)
                    .expect("a key such as ctrl-k");
                window
                    .update(cx, |_, window, cx| {
                        window.dispatch_keystroke(key.clone(), cx);
                        let up = KeyUpEvent { keystroke: key };
                        window.dispatch_event(PlatformInput::KeyUp(up), cx);
                    })
                    .ok();
            }
            Self::Type(text) => {
                for letter in text.chars() {
                    let key = Keystroke {
                        key: letter.to_lowercase().collect(),
                        key_char: Some(letter.to_string()),
                        ..Default::default()
                    };
                    window
                        .update(cx, |_, window, cx| window.dispatch_keystroke(key, cx))
                        .ok();
                }
            }
            Self::Wait(ms) => return wait(cx, *ms).await,
            Self::Background => cx.update(|cx| {
                cx.update_settings(|settings| {
                    settings.discord_presence = false;
                    settings.close_to_tray = true;
                    settings.notify_track_change = true;
                });
            }),
            Self::Volume(volume) => {
                cx.update(|cx| cx.update_player(|player| player.set_volume(*volume)));
            }
        }
        wait(cx, 500).await;
    }
}

/// Signs in to the local test server, once per profile.
async fn connect(cx: &mut AsyncApp) -> Provider {
    let started = Instant::now();
    let mut asked = false;
    loop {
        let (status, provider, session) = cx.update(|cx| {
            let session = cx.session();
            let services = cx.services();
            (session.status, cx.provider(), services.session.clone())
        });
        match (status, provider) {
            (SessionStatus::Ready, Some(provider)) => return provider,
            (SessionStatus::SignedOut, _) if !asked => {
                asked = true;
                musify_core::io::run(move || {
                    let file = std::fs::read("devservers/test-servers.json").expect("test servers");
                    let file: serde_json::Value = serde_json::from_slice(&file).expect("JSON");
                    let value = |key: &str| {
                        let value = file["navidrome"][key].as_str();
                        value.expect("a login for the test server").to_owned()
                    };
                    let input = LoginInput {
                        url: value("url"),
                        username: value("username"),
                        password: value("password"),
                        name: Some("Navidrome (lokal)".into()),
                    };
                    let probe = SubsonicFactory.probe(&input.url).expect("an answer");
                    let login = SubsonicFactory
                        .login(&input, &probe.expect("a Subsonic server"))
                        .expect("signed in");
                    session.add_server(login).expect("stored");
                });
            }
            _ => {}
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "no connection: {status:?}"
        );
        wait(cx, 100).await;
    }
}

/// The items version 1 was photographed with: the ones with the most tracks.
struct Items {
    album: String,
    artist: String,
    search: String,
    playlist: String,
    genre: String,
}

impl Items {
    fn choose(provider: &Provider) -> musify_core::provider::Result<Self> {
        let options = AlbumListOptions {
            size: Some(50),
            ..Default::default()
        };
        let albums = provider.album_list(AlbumListType::AlphabeticalByName, &options)?;
        // The first of the longest, as before.
        let longest = albums
            .iter()
            .map(|a| a.track_count)
            .max()
            .unwrap_or_default();
        let album = albums.iter().find(|a| a.track_count == longest);
        let playlists = provider.playlists()?;
        let longest = playlists.iter().map(|p| p.track_count).max();
        let playlist = playlists.iter().find(|p| Some(p.track_count) == longest);
        let genres = provider.genres()?;
        Ok(Self {
            album: album.map(|a| a.id.clone()).unwrap_or_default(),
            artist: album
                .and_then(|a| a.artists.first()?.id.clone())
                .unwrap_or_default(),
            search: album
                .and_then(|a| a.name.split(' ').next().map(str::to_owned))
                .unwrap_or_default(),
            playlist: playlist.map(|p| p.id.clone()).unwrap_or_default(),
            genre: genres.first().map(|g| g.name.clone()).unwrap_or_default(),
        })
    }

    fn route(&self, page: &str, argument: Option<String>) -> Option<Route> {
        let or = |usual: &str| argument.clone().unwrap_or_else(|| usual.to_owned());
        Some(match page {
            "home" => Route::Home,
            "search" => Route::Search(argument.unwrap_or_default()),
            "search-results" => Route::Search(or(&self.search)),
            "album" => Route::Album(or(&self.album)),
            "artist" => Route::Artist(or(&self.artist)),
            "playlist" => Route::Playlist(or(&self.playlist)),
            "liked" => Route::Liked,
            "genre" => Route::Genre(or(&self.genre)),
            "stats" => Route::Stats,
            "auto" => Route::Auto(or("heavy-rotation")),
            "recap" => {
                let year = chrono::Datelike::year(&chrono::Local::now());
                Route::Recap(argument.map_or(Some(year), |year| year.parse().ok())?)
            }
            "downloads" => Route::Downloads,
            "albums" => Route::Albums(AlbumListType::RecentlyAdded),
            "settings" => Route::Settings,
            "equalizer" => Route::Equalizer,
            "lyrics" => Route::Lyrics,
            _ => return None,
        })
    }
}

/// The same paused track as on the pictures of version 1.
fn prepare_player(provider: &Provider, cx: &mut AsyncApp) {
    let tracks = provider.starred().expect("favorites").tracks;
    let start = tracks.iter().position(|track| track.title == "Part Two");
    let name = musify_core::i18n::t("library.likedSongs");
    let context = PlayContext::new(ContextKind::Liked, None, &name);
    cx.update(|cx| {
        cx.update_player(|player| {
            player.set_volume(0.);
            player.play_tracks(tracks, start.unwrap_or(0), context);
        });
    });
}

/// An invented listening history for the statistics, if a file with one lies beside the pictures.
fn prepare_history(dir: &Path, provider: &Provider, cx: &mut AsyncApp) {
    let history = cx.update(|cx| cx.services().history.clone());
    let server = &provider.server().id;
    if history.years(server).is_ok_and(|years| !years.is_empty()) {
        return;
    }
    let Ok(file) = std::fs::read(dir.join("../demo-history.json")) else {
        return;
    };
    let plays: Vec<serde_json::Value> = serde_json::from_slice(&file).expect("a history");
    for play in plays {
        let text = |key: &str| play[key].as_str().map(str::to_owned);
        let flag = |key: &str| play[key].as_bool().unwrap_or_default();
        let play = PlayRecord {
            server_id: server.clone(),
            track_id: text("trackId").unwrap_or_default(),
            started_at: play["startedAt"].as_i64().unwrap_or_default(),
            played_ms: play["playedMs"].as_u64().unwrap_or_default(),
            duration_ms: play["durationMs"].as_u64().unwrap_or_default(),
            completed: flag("completed"),
            skipped: flag("skipped"),
            counted: flag("counted"),
            context_type: text("contextType"),
            context_id: text("contextId"),
            title: text("title").unwrap_or_default(),
            artist: text("artist").unwrap_or_default(),
            artist_id: text("artistId"),
            album: text("album"),
            album_id: text("albumId"),
            genre: text("genre"),
            cover: text("cover"),
            tz_offset_min: play["tzOffsetMin"].as_i64().unwrap_or_default() as i32,
        };
        history.record(&play).expect("recorded");
    }
}

async fn draw_pages(dir: &Path, names: &[String], cx: &mut AsyncApp) {
    let provider = connect(cx).await;
    prepare_history(dir, &provider, cx);
    let opened = cx.update(|cx| {
        let options = options(cx);
        cx.open_window(options, |window, cx| {
            let shell = cx.new(|cx| Shell::new(window, cx));
            cx.new(|cx| Root::new(shell, window, cx))
        })
    });
    let window: AnyWindowHandle = opened.await.expect("a window").into();
    let items = Items::choose(&provider).expect("music on the test server");
    prepare_player(&provider, cx);
    wait(cx, 900).await;
    cx.update(|cx| {
        cx.update_player(|player| {
            player.set_playing(false);
            player.seek(0);
        });
    });
    wait(cx, 300).await;
    // Shown like on the old pictures; nothing plays any more.
    cx.update(|cx| cx.update_player(|player| player.set_volume(0.8)));
    let mut current = SIZE;
    for text in names {
        let shot = Shot::parse(text).unwrap_or_else(|| panic!("not a shot: {text}"));
        let route = items
            .route(&shot.page, shot.argument.clone())
            .unwrap_or_else(|| panic!("no such page: {}", shot.page));
        window
            .update(cx, |_, window, cx| {
                musify_ui::close_menu(window, cx);
                if shot.size != current {
                    window.resize(size(px(shot.size.0), px(shot.size.1)));
                }
                // By way of another page, so that nothing is left from an earlier picture of it.
                cx.navigate(match route {
                    Route::Home => Route::Settings,
                    _ => Route::Home,
                });
                cx.navigate(route);
            })
            .ok();
        current = shot.size;
        wait(cx, 1500).await;
        for step in &shot.steps {
            step.run(window, cx).await;
        }
        window
            .update(cx, |_, window, _| save(window, dir, &shot.name))
            .ok();
    }
    cx.update(|cx| cx.update_player(|player| player.set_playing(false)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_shots() {
        let shot = Shot::parse("menu=album/7:820x640@right:5,6@key:ctrl-k").unwrap();
        assert_eq!(
            (&*shot.name, &*shot.page, shot.size),
            ("menu", "album", (820., 640.))
        );
        assert_eq!(shot.argument.as_deref(), Some("7"));
        assert_eq!(shot.steps[0], Step::Click(MouseButton::Right, 5., 6.));
        assert_eq!(shot.steps[1], Step::Key("ctrl-k".into()));
        assert_eq!(Shot::parse("home").unwrap().name, "home");
        assert!(Shot::parse("home@jump:1").is_none());
    }
}
