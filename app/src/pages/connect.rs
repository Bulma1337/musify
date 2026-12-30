//! The sign-in screen: server address with automatic detection of the server type, and the login.
//! Shown before the first server, after a refused login and for adding another server.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Bounds, ClickEvent, Context, Entity, FocusHandle, Hsla, Image, ImageFormat, KeyDownEvent,
    PathBuilder, Pixels, Role, SharedString, Task, Window, canvas, div, img, point, px,
};
use musify_core::http;
use musify_core::i18n::{t, t_with};
use musify_core::jellyfin::JellyfinFactory;
use musify_core::persist::Persist;
use musify_core::provider::{LoginInput, ProviderError, ServerProbe};
use musify_core::registry::Factories;
use musify_core::secrets::SecretError;
use musify_core::session::Session;
use musify_core::subsonic::SubsonicFactory;
use musify_ui::*;

use crate::state::data::error_text;
use crate::state::{self, AppState as _};

/// The address is looked at this long after the last keystroke.
const DETECT_PAUSE: Duration = Duration::from_millis(600);
/// Shorter addresses are not worth a request.
const DETECT_MIN_CHARS: usize = 4;
/// Ellipses that make up the glow at the top; more would not add visible steps.
const GLOW_STEPS: u32 = 48;

/// What is known about the typed address.
enum Detection {
    Idle,
    Checking,
    /// `input` and `insecure` are what was detected: the fields may have changed since.
    Found {
        probe: ServerProbe,
        input: String,
        insecure: bool,
    },
    Failed(SharedString),
}

/// Why signing in did not work.
enum Failure {
    Server(ProviderError),
    /// The password could not be stored.
    Store(SecretError),
}

/// What one press of "Connect" works with. Not `Debug`: it holds the password.
struct Attempt {
    url: String,
    username: String,
    password: String,
    insecure: bool,
    /// The detection result, if it is still the one for the typed address.
    probe: Option<ServerProbe>,
}

pub struct ConnectServer {
    /// It was opened from the running app, which "Cancel" returns to.
    cancel: bool,
    focus: FocusHandle,
    scroll: Scroll,
    url: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    insecure: bool,
    detection: Detection,
    /// The waiting time before a detection; replacing it starts over.
    pause: Option<Task<()>>,
    /// Number of the newest address: answers for older ones are dropped.
    generation: u64,
    /// Addresses whose certificate check was changed here, to be undone on cancel.
    touched: Vec<String>,
    submitting: bool,
    error: Option<SharedString>,
}

impl ConnectServer {
    pub fn new(cancel: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        let url = text_input("", "https://music.example.com", window, cx);
        let username = text_input("", "", window, cx);
        let password = text_input("", "", window, cx);
        password.update(cx, |state, cx| state.set_masked(true, window, cx));
        cx.subscribe_in(
            &url,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => this.address_changed(cx),
                InputEvent::PressEnter { .. } => this.submit(cx),
                _ => {}
            },
        )
        .detach();
        for field in [&username, &password] {
            cx.subscribe_in(
                field,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    // The button depends on whether there is a password.
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.submit(cx),
                    _ => {}
                },
            )
            .detach();
        }
        url.update(cx, |url, cx| url.focus(window, cx));
        let error = cx.session().error.as_ref().map(error_text).map(Into::into);
        Self {
            cancel,
            focus: cx.focus_handle(),
            scroll: Scroll::new(),
            url,
            username,
            password,
            insecure: false,
            detection: Detection::Idle,
            pause: None,
            generation: 0,
            touched: Vec::new(),
            submitting: false,
            error,
        }
    }

    fn address(&self, cx: &Context<Self>) -> String {
        self.url.read(cx).value().trim().to_owned()
    }

    /// The address or the certificate switch changed: detect again after a pause.
    fn address_changed(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.pause = None;
        if !long_enough(&self.address(cx)) {
            self.detection = Detection::Idle;
        } else {
            self.pause = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DETECT_PAUSE).await;
                // The form may be gone by now.
                this.update(cx, |this, cx| this.detect(cx)).ok();
            }));
        }
        cx.notify();
    }

    fn detect(&mut self, cx: &mut Context<Self>) {
        let input = self.address(cx);
        let (insecure, generation) = (self.insecure, self.generation);
        self.detection = Detection::Checking;
        self.allow_insecure(&input, insecure);
        let persist = cx.services().persist.clone();
        let form = cx.weak_entity();
        let asked = input.clone();
        state::background(
            cx,
            move || factories(persist).detect_server(&asked),
            move |result, cx| {
                form.update(cx, |form, cx| {
                    if form.generation != generation {
                        return;
                    }
                    form.detection = match result {
                        Ok(probe) => Detection::Found {
                            probe,
                            input,
                            insecure,
                        },
                        Err(error) => Detection::Failed(error_text(&error).into()),
                    };
                    cx.notify();
                })
                .ok();
            },
        );
        cx.notify();
    }

    /// Applies the certificate switch to the typed address, so a self-signed server can be detected.
    fn allow_insecure(&mut self, input: &str, insecure: bool) {
        let url = with_scheme(input);
        http::set_insecure_tls(&url, insecure);
        self.touched.push(url);
    }

    fn set_insecure(&mut self, insecure: bool, cx: &mut Context<Self>) {
        self.insecure = insecure;
        self.address_changed(cx);
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let url = self.address(cx);
        let password = self.password.read(cx).value().to_string();
        if self.submitting || !can_submit(&url, &password) {
            return;
        }
        self.error = None;
        self.submitting = true;
        // Submitted before the new address was detected: the old result would get the password.
        let probe = match &self.detection {
            Detection::Found {
                probe,
                input,
                insecure,
            } if *input == url && *insecure == self.insecure => Some(probe.clone()),
            _ => {
                self.allow_insecure(&url, self.insecure);
                None
            }
        };
        let attempt = Attempt {
            url,
            username: self.username.read(cx).value().trim().to_owned(),
            password,
            insecure: self.insecure,
            probe,
        };
        let persist = cx.services().persist.clone();
        let session = cx.services().session.clone();
        let form = cx.weak_entity();
        state::background(
            cx,
            move || sign_in(attempt, factories(persist), &session),
            move |result, cx| {
                // While connecting the shell shows a spinner instead: then the form is gone.
                form.update(cx, |form, cx| {
                    form.submitting = false;
                    form.error = match result {
                        Ok(()) => None,
                        Err(Failure::Server(error)) => Some(error_text(&error).into()),
                        Err(Failure::Store(error)) => {
                            log::error!("the login could not be saved: {error}");
                            Some(t("errors.unknown").into())
                        }
                    };
                    cx.notify();
                })
                .ok();
            },
        );
        cx.notify();
    }

    /// Back to the running app.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        // Detection may have changed the certificate check of a saved server (another account on
        // it): put back what the saved servers say.
        for url in self.touched.drain(..) {
            http::set_insecure_tls(&url, false);
        }
        for server in &cx.session().servers {
            http::set_insecure_tls(&server.url, server.allow_insecure_tls.unwrap_or(false));
        }
        cx.services().session.set_adding(false);
    }

    fn header(&self) -> impl IntoElement + use<> {
        let title = if self.cancel {
            "onboarding.addTitle"
        } else {
            "onboarding.title"
        };
        div()
            .mb(u(8.))
            .flex()
            .flex_col()
            .items_center()
            .gap(u(12.))
            .text_center()
            .child(logo())
            .child(
                div()
                    .w_full()
                    .type_px(28., 35.)
                    .extrabold()
                    .tight()
                    .child(t(title)),
            )
            .child(
                div()
                    .w_full()
                    .text_color(theme::subdued())
                    .child(t("onboarding.subtitle")),
            )
    }

    /// The line below the address field.
    fn detection_hint(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let line = |mark: gpui::AnyElement, text: SharedString| {
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(div().flex_none().child(mark))
                .child(div().min_w_0().child(text))
        };
        match &self.detection {
            Detection::Idle => div().child(t("onboarding.urlHint")),
            Detection::Checking => line(
                Spinner::new(14.).into_any_element(),
                t("onboarding.detecting").into(),
            ),
            Detection::Found { probe, .. } => {
                let (kind, version) = (&probe.server_type, &probe.server_version);
                let server = server_label(kind.as_deref(), version.as_deref());
                line(
                    icon(Icon::CircleCheck)
                        .color(cx.accent().base)
                        .into_any_element(),
                    t_with("onboarding.detected", &[("server", server.into())]).into(),
                )
                .text_color(theme::text())
            }
            Detection::Failed(message) => line(
                icon(Icon::CircleX)
                    .color(theme::danger())
                    .into_any_element(),
                message.clone(),
            ),
        }
        .into_any_element()
    }

    fn insecure_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let label = t("onboarding.allowInsecure");
        let form = cx.entity();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(u(16.))
            .child(
                div()
                    .id("insecure-label")
                    .min_w_0()
                    .type_sm()
                    .text_color(theme::subdued())
                    .child(label.clone())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_insecure(!this.insecure, cx);
                    })),
            )
            .child(div().flex_none().child(
                Switch::new("insecure-tls", label, self.insecure).on_change(move |on, _, cx| {
                    form.update(cx, |form, cx| form.set_insecure(on, cx))
                }),
            ))
    }
}

impl Render for ConnectServer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can = can_submit(&self.address(cx), &self.password.read(cx).value());
        let glow = cx.accent().soft();
        let form = div()
            .w_full()
            .max_w(u(440.))
            .flex()
            .flex_col()
            .gap(u(16.))
            .px(u(24.))
            .py(u(32.))
            .child(self.header())
            .child(TextField::new(t("onboarding.url"), &self.url).hint(self.detection_hint(cx)))
            .child(TextField::new(t("onboarding.username"), &self.username))
            .child(
                TextField::new(t("onboarding.password"), &self.password)
                    .revealable(t("common.showPassword"), t("common.hidePassword"))
                    .hint(t("onboarding.passwordHint")),
            )
            .child(self.insecure_row(cx))
            .children(self.error.clone().map(|error| {
                div()
                    .id("connect-error")
                    .role(Role::Alert)
                    .rounded(u(6.))
                    .bg(theme::danger().opacity(0.15))
                    .px(u(16.))
                    .py(u(12.))
                    .type_sm()
                    .text_color(theme::text())
                    .child(error)
            }))
            .child(
                Button::new("connect", t("onboarding.connect"))
                    .size(ButtonSize::Lg)
                    .loading(self.submitting)
                    .disabled(!can)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.submit(cx))),
            )
            .children(self.cancel.then(|| {
                Button::new("cancel", t("onboarding.cancel"))
                    .ghost()
                    .disabled(self.submitting)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx)))
            }))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(u(8.))
                    .font_px(13.)
                    .text_color(theme::subdued())
                    .child(div().flex_none().mt(u(2.)).child(icon(Icon::ShieldCheck)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(t("onboarding.secureStorage")),
                    ),
            );

        div()
            .track_focus(&self.focus)
            .relative()
            .size_full()
            // Nothing else in the window moves the focus with Tab.
            .on_key_down(|event: &KeyDownEvent, window, cx| {
                let modifiers = event.keystroke.modifiers;
                if event.keystroke.key != "tab" || modifiers.control || modifiers.alt {
                    return;
                }
                if modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                window.prevent_default();
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| paint_glow(bounds, glow, window),
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(
                scroll_area("connect", &self.scroll)
                    .min_h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(form),
            )
    }
}

/// `radial-gradient(ellipse at top, color, transparent 60%)`: GPUI has no radial gradients, so
/// half ellipses lie on each other, each adding the same share of the color.
fn paint_glow(bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    const POINTS: u32 = 48;
    let width = bounds.size.width / px(1.);
    let height = bounds.size.height / px(1.);
    let middle = bounds.origin.x / px(1.) + width / 2.;
    let top = bounds.origin.y / px(1.);
    // CSS sizes the ellipse to reach the farthest corner; the color ends at 60 % of that.
    let reach = 0.6 * std::f32::consts::SQRT_2;
    let (across, down) = (width / 2. * reach, height * reach);
    for step in 0..GLOW_STEPS {
        let size = (GLOW_STEPS - step) as f32 - 0.5;
        let size = size / GLOW_STEPS as f32;
        let mut path = PathBuilder::fill();
        for index in 0..=POINTS {
            let angle = std::f32::consts::PI * index as f32 / POINTS as f32;
            let at = point(
                px(middle + across * size * angle.cos()),
                px(top + down * size * angle.sin()),
            );
            if index == 0 {
                path.move_to(at);
            } else {
                path.line_to(at);
            }
        }
        if let Ok(path) = path.build() {
            let a = layer_share(step, color.a);
            window.paint_path(path, Hsla { a, ..color });
        }
    }
}

/// Alpha of the layer `step` (outermost first), so that all up to it cover
/// `peak * (step + 1) / GLOW_STEPS` together.
fn layer_share(step: u32, peak: f32) -> f32 {
    let one = peak / GLOW_STEPS as f32;
    one / (1. - one * step as f32)
}

fn logo() -> gpui::Img {
    static LOGO: OnceLock<Arc<Image>> = OnceLock::new();
    let logo = LOGO.get_or_init(|| {
        let bytes = assets::LOGO.to_vec();
        Arc::new(Image::from_bytes(ImageFormat::Svg, bytes))
    });
    img(logo.clone()).flex_none().size(u(48.))
}

/// The adapters the session uses too; it does not hand its own out.
fn factories(persist: Persist) -> Factories {
    Factories {
        subsonic: Arc::new(SubsonicFactory),
        jellyfin: Arc::new(JellyfinFactory { persist }),
    }
}

/// Detects (if still needed), logs in and saves the server. Blocks.
fn sign_in(attempt: Attempt, factories: Factories, session: &Session) -> Result<(), Failure> {
    let probe = match attempt.probe {
        Some(probe) => probe,
        None => factories
            .detect_server(&attempt.url)
            .map_err(Failure::Server)?,
    };
    http::set_insecure_tls(&probe.url, attempt.insecure);
    let input = LoginInput {
        url: probe.url.clone(),
        username: attempt.username,
        password: attempt.password,
        name: None,
    };
    let mut result = factories
        .get(probe.kind)
        .login(&input, &probe)
        .map_err(Failure::Server)?;
    result.server.allow_insecure_tls = attempt.insecure.then_some(true);
    session.add_server(result).map_err(Failure::Store)
}

fn long_enough(address: &str) -> bool {
    address.trim().chars().count() >= DETECT_MIN_CHARS
}

/// An API key needs no username, so only the address and the password are required.
fn can_submit(address: &str, password: &str) -> bool {
    !address.trim().is_empty() && !password.is_empty()
}

/// The typed address as the detection will try it first.
fn with_scheme(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        input.to_owned()
    } else {
        format!("https://{input}")
    }
}

/// "Navidrome 0.64.2" for the detection hint.
fn server_label(server_type: Option<&str>, version: Option<&str>) -> String {
    let name = match server_type {
        Some(kind) => match kind.to_lowercase().as_str() {
            "navidrome" => "Navidrome",
            "gonic" => "Gonic",
            "airsonic" => "Airsonic",
            "airsonic-advanced" => "Airsonic-Advanced",
            "ampache" => "Ampache",
            "lms" => "LMS",
            "jellyfin" => "Jellyfin",
            _ => kind,
        },
        None => "Subsonic",
    };
    match version.map(without_build) {
        Some(version) if !version.is_empty() => format!("{name} {version}"),
        _ => name.to_owned(),
    }
}

/// Navidrome reports e.g. "0.64.2 (10114574)"; the build hash in parentheses is noise for users.
fn without_build(version: &str) -> &str {
    let version = version.trim();
    let Some(inner) = version.strip_suffix(')') else {
        return version;
    };
    let from = inner.rfind(')').map_or(0, |at| at + 1);
    match inner[from..].find('(') {
        Some(open) => version[..from + open].trim_end(),
        None => version,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_strip_the_build_hash() {
        let label = server_label(Some("navidrome"), Some("0.64.2 (10114574)"));
        assert_eq!(label, "Navidrome 0.64.2");
    }

    #[test]
    fn labels_keep_plain_versions_and_unknown_types() {
        assert_eq!(server_label(Some("foo"), Some("1.2")), "foo 1.2");
        assert_eq!(server_label(None, None), "Subsonic");
        assert_eq!(server_label(Some("LMS"), Some("(abc)")), "LMS");
    }

    #[test]
    fn detection_and_submitting_need_enough_input() {
        assert!(!long_enough(" abc "));
        assert!(long_enough("nas1"));
        assert!(can_submit("nas", "secret"));
        assert!(!can_submit("  ", "secret"));
        assert!(!can_submit("nas", ""));
    }

    #[test]
    fn an_address_without_scheme_is_tried_with_https() {
        assert_eq!(with_scheme("nas:4533"), "https://nas:4533");
        assert_eq!(with_scheme("HTTP://nas"), "HTTP://nas");
    }

    #[test]
    fn the_glow_layers_add_up_to_the_color() {
        let mut left = 1.;
        for step in 0..GLOW_STEPS {
            left *= 1. - layer_share(step, 0.22);
        }
        assert!((1. - left - 0.22_f32).abs() < 1e-4);
    }
}
