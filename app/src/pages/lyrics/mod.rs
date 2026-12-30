//! The lyrics of the playing track, moving along with it.

mod line;
mod preview;

pub use preview::LyricsPreview;

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Hsla, KeyDownEvent, MouseDownEvent, Role,
    ScrollEvent, SharedString, Subscription, Task, Window, div, linear_color_stop, linear_gradient,
    px,
};
use musify_core::color::{darken, mix_hex};
use musify_core::i18n::format::format_signed;
use musify_core::i18n::{t, t_with};
use musify_core::layout::PlayerView;
use musify_core::lyrics::clock::{
    AUTO_SCROLL_PAUSE_MS, LINE_INTERVAL_MS, active_line_index, focus_scroll_top, line_state,
    lyric_time_ms, word_fills,
};
use musify_core::lyrics::timing::{
    display_start_ms, lyrics_offset, nudge_lyrics_offset, set_lyrics_offset,
};
use musify_core::model::{Lyrics, LyricsSource, Track};
use musify_ui::motion::ease;
use musify_ui::scroll::SCROLLBAR;
use musify_ui::*;

use self::line::{
    Content, Karaoke, LINE_HEIGHT, Measured, Tween, measure, synced_line, words_text,
};
use crate::media::FALLBACK_COLOR;
use crate::state::lyrics::{LyricsClock, is_running, lyrics};
use crate::state::{self, AppState as _, Route, track_color};

/// Padding above the first line.
const TOP: f32 = 24.;
/// Width of the column of lines.
const COLUMN: f32 = 832.;
/// Duration of the glide to the next line.
const GLIDE_MS: f32 = 450.;
/// Scroll positions are set at once while the view has only just appeared and is still being laid
/// out.
const SETTLING: Duration = Duration::from_millis(250);
/// What one press of an arrow key scrolls.
const ARROW_STEP: f32 = 40.;

/// `clamp(1.375rem, 0.9rem + 3.2cqw, 2.75rem)` for a column of this width.
fn line_font(width: f32) -> f32 {
    (14.4 + 0.032 * width).clamp(22., 44.)
}

/// `clamp(1.125rem, 0.85rem + 1.8cqw, 1.75rem)`.
fn plain_font(width: f32) -> f32 {
    (13.6 + 0.018 * width).clamp(18., 28.)
}

fn close(cx: &mut App) {
    if cx.router().can_go_back() {
        cx.go_back();
    } else {
        cx.navigate(Route::Home);
    }
}

fn close_button() -> IconButton {
    IconButton::new("lyrics-close", Icon::X, t("lyrics.close"))
        .icon_size(20.)
        .on_click(|_, _, cx| close(cx))
}

/// A message in the middle: nothing playing, or no lyrics.
fn empty_state(title: String, hint: Option<String>) -> Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .px(u(32.))
        .child(
            div()
                .w_full()
                .max_w(u(448.))
                .flex()
                .flex_col()
                .items_center()
                .gap(u(12.))
                .text_center()
                .child(icon(Icon::MicVocal).size(40.).color(theme::white(0.6)))
                .child(div().w_full().type_xl().bold().child(title))
                .children(hint.map(|hint| {
                    div()
                        .w_full()
                        .type_sm()
                        .text_color(theme::white(0.7))
                        .child(hint)
                })),
        )
}

/// "−, current value, +, reset" for the lyrics of one track.
fn offset_control(track_id: &str, cx: &App) -> impl IntoElement + use<> {
    let offset = lyrics_offset(&cx.services().persist, track_id);
    let value = format_signed(offset as f64 / 1000., 1, 1);
    let nudge = |id: &'static str, sign: Icon, label: &str, direction: i64| {
        let track = track_id.to_owned();
        IconButton::new(id, sign, t(label))
            .icon_size(16.)
            .on_click(move |_, _, cx| {
                nudge_lyrics_offset(&cx.services().persist, &track, direction);
                cx.touch();
            })
    };
    let track = track_id.to_owned();
    div()
        .id("lyrics-offset")
        .role(Role::Group)
        .aria_label(SharedString::from(t("lyrics.offsetLabel")))
        .flex()
        .items_center()
        .gap(u(4.))
        .child(nudge("lyrics-earlier", Icon::Minus, "lyrics.earlier", -1))
        .child(
            div()
                .min_w(u(48.))
                .text_center()
                .type_xs()
                .semibold()
                .tabular()
                .child(t_with("lyrics.offsetValue", &[("value", value.into())])),
        )
        .child(nudge("lyrics-later", Icon::Plus, "lyrics.later", 1))
        .child(
            IconButton::new("lyrics-reset", Icon::RotateCcw, t("lyrics.resetOffset"))
                .icon_size(15.)
                .disabled(offset == 0)
                .on_click(move |_, _, cx| {
                    set_lyrics_offset(&cx.services().persist, &track, 0);
                    cx.touch();
                }),
        )
}

fn source_key(source: LyricsSource) -> &'static str {
    match source {
        LyricsSource::Server => "lyrics.sources.server",
        LyricsSource::Lrclib => "lyrics.sources.lrclib",
        LyricsSource::Local => "lyrics.sources.local",
    }
}

pub struct LyricsPage {
    lines: Entity<LyricsLines>,
    /// Escape closes the page.
    _escape: Subscription,
}

impl LyricsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        // Pages are kept after they were left, so the key only counts while this visit is shown.
        let entry = cx.router().entry();
        let escape = cx.intercept_keystrokes(move |event, _, cx| {
            let key = &event.keystroke;
            if key.key == "escape"
                && !key.modifiers.modified()
                && !musify_ui::overlay::is_open(cx)
                && cx.router().entry() == entry
                && cx.player_view() == PlayerView::Shell
            {
                close(cx);
            }
        });
        Self {
            lines: cx.new(LyricsLines::new),
            _escape: escape,
        }
    }

    fn playing(
        &mut self,
        track: &Track,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let found = lyrics(track, cx).data;
        let shown = found.as_ref().and_then(|found| found.lyrics.as_ref());
        let color = track_color(track, cx).unwrap_or(FALLBACK_COLOR);
        let (top, bottom) = (darken(color, 0.62), darken(color, 0.36));

        // The soft edges of the lines fade into the background color at their own height.
        let page = Probe::new("lyrics-page", window, cx);
        let body = Probe::new("lyrics-body", window, cx);
        let height = page.bounds().size.height;
        let at = |y: gpui::Pixels, fallback: f64| {
            let share = if height > px(0.) {
                f64::from((y - page.bounds().top()) / height)
            } else {
                fallback
            };
            theme::hex(mix_hex(top, bottom, share.clamp(0., 1.)))
        };
        let backdrop = (at(body.bounds().top(), 0.), at(body.bounds().bottom(), 1.));
        self.lines
            .update(cx, |lines, _| lines.backdrop = Some(backdrop));

        let header = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(u(16.))
            .gap_y(u(8.))
            .px(u(16.))
            .py(u(12.))
            .child(
                div()
                    .flex_1()
                    .min_w(u(192.))
                    .child(div().type_base().bold().child(track.title.clone()))
                    .child(
                        div()
                            .type_sm()
                            .text_color(theme::white(0.7))
                            .child(track.artist_line.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .ml_auto()
                    .children(
                        shown
                            .filter(|lyrics| lyrics.synced)
                            .map(|_| offset_control(&track.id, cx)),
                    )
                    .child(close_button()),
            );
        let credit = shown.map(|lyrics| {
            let source = t(source_key(lyrics.source));
            div()
                .flex_none()
                .px(u(32.))
                .py(u(8.))
                .text_center()
                .type_xs()
                .text_color(theme::white(0.6))
                .child(t_with("lyrics.credit", &[("source", source.into())]))
        });

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(linear_gradient(
                180.,
                linear_color_stop(theme::hex(top), 0.),
                linear_color_stop(theme::hex(bottom), 1.),
            ))
            .child(page.watch())
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(body.watch())
                    .child(self.lines.clone()),
            )
            .children(credit)
            .into_any_element()
    }
}

impl Render for LyricsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(track) = cx.player().track().cloned() {
            return self.playing(&track, window, cx);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::surface())
            .child(
                div()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .px(u(16.))
                    .py(u(12.))
                    .child(close_button()),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(empty_state(t("lyrics.nothingPlaying"), None)),
            )
            .into_any_element()
    }
}

/// The lyrics of the playing track as a view that follows the music and fills its (relative) parent:
/// synced lines with a click to seek, plain text, or why there is nothing.
pub struct LyricsLines {
    scroll: Scroll,
    focus: FocusHandle,
    clock: LyricsClock,
    /// The track shown, and a number that changes with it (for element ids).
    track: String,
    generation: usize,
    measured: Measured,
    /// Where the view was last sent, and the way there.
    target: Option<f32>,
    glide: Option<Tween>,
    /// The user scrolled by hand a moment ago; the task ends that.
    resume: Option<Task<()>>,
    shown_since: Instant,
    /// The background at the upper and lower edge, for the fading edges.
    pub backdrop: Option<(Hsla, Hsla)>,
}

impl LyricsLines {
    pub fn new(cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        state::follow_progress(cx);
        Self {
            scroll: Scroll::new(),
            focus: cx.focus_handle(),
            clock: LyricsClock::default(),
            track: String::new(),
            generation: 0,
            measured: Measured::default(),
            target: None,
            glide: None,
            resume: None,
            shown_since: Instant::now(),
            backdrop: None,
        }
    }

    /// Another track starts at the top and follows again.
    fn show(&mut self, track: &str) {
        if self.track == track {
            return;
        }
        self.track = track.to_owned();
        self.generation += 1;
        self.measured.borrow_mut().clear();
        self.scroll.set_top(0.);
        self.target = None;
        self.glide = None;
        self.resume = None;
        self.shown_since = Instant::now();
    }

    fn pause(&mut self, cx: &mut Context<Self>) {
        self.glide = None;
        self.target = None;
        // Replacing the task cancels the older wait.
        self.resume = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(AUTO_SCROLL_PAUSE_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.resume = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let page = self.scroll.viewport().size.height / px(1.) * 0.875;
        let top = self.scroll.top();
        let to = match event.keystroke.key.as_str() {
            "up" => top - upx(ARROW_STEP, window) / px(1.),
            "down" => top + upx(ARROW_STEP, window) / px(1.),
            "pageup" => top - page,
            "pagedown" => top + page,
            "home" => 0.,
            "end" => self.scroll.max(),
            _ => return,
        };
        self.pause(cx);
        self.scroll.glide_to(to, window);
        cx.stop_propagation();
    }

    /// Brings the line `index` of `count` to its place, unless the user is looking elsewhere.
    fn follow_line(&mut self, index: usize, count: usize, window: &mut Window, cx: &App) {
        if self.resume.is_some() {
            return;
        }
        let zoom = upx(1., window) / px(1.);
        let place = {
            let measured = self.measured.borrow();
            (measured.len() == count)
                .then(|| measured.get(index).copied())
                .flatten()
        };
        let viewport = self.scroll.viewport().size.height / px(1.);
        if let Some((top, height)) = place
            && viewport > 0.
        {
            let target = focus_scroll_top(TOP + top / zoom, height / zoom, viewport / zoom) * zoom;
            let target = target.min(self.scroll.max()).max(0.);
            if self.target.is_none_or(|old| (old - target).abs() > 1.) {
                self.target = Some(target);
                if cx.reduce_motion() || self.shown_since.elapsed() < SETTLING {
                    self.glide = None;
                    self.scroll.set_top(target);
                } else {
                    self.glide = Some(Tween::new(self.scroll.top(), target, GLIDE_MS));
                }
            }
        }
        if let Some(glide) = self.glide {
            let (top, moving) = glide.now(ease);
            self.scroll.set_top(top);
            if moving {
                window.request_animation_frame();
            } else {
                self.glide = None;
            }
        }
    }

    fn synced(
        &mut self,
        track: &Track,
        lyrics: &Lyrics,
        font: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let offset = lyrics_offset(&cx.services().persist, &track.id);
        let time = lyric_time_ms(self.clock.position_ms(cx), lyrics, offset);
        let active = active_line_index(&lyrics.lines, time);
        self.follow_line(active.unwrap_or(0), lyrics.lines.len(), window, cx);

        // Every frame only while words fill up; otherwise often enough to change lines in time.
        if is_running(cx) {
            let words = active
                .and_then(|i| lyrics.lines.get(i))
                .is_some_and(|line| line.words.as_ref().is_some_and(|w| !w.is_empty()));
            if words {
                window.request_animation_frame();
            } else {
                let pause = Duration::from_millis(LINE_INTERVAL_MS);
                redraw_in("lyrics-tick", pause, window, cx);
            }
        }

        let mut rows = Vec::with_capacity(lyrics.lines.len());
        for (index, line) in lyrics.lines.iter().enumerate() {
            let state = line_state(index, active);
            let content = if line.text.trim().is_empty() {
                Content::Spacer
            } else {
                match &line.words {
                    Some(words) if active == Some(index) && !words.is_empty() => {
                        let (text, ranges) = words_text(words);
                        let next = lyrics.lines.get(index + 1).and_then(|next| next.start_ms);
                        Content::Words(Karaoke {
                            text: text.into(),
                            words: ranges,
                            fills: word_fills(line, time, next),
                        })
                    }
                    _ => Content::Text(line.text.clone().into()),
                }
            };
            let at = line
                .start_ms
                .map(|start| display_start_ms(lyrics, start, offset));
            let seek = move |cx: &mut App| {
                if let Some(at) = at {
                    cx.update_player(|player| player.seek(at));
                }
            };
            let key = self.generation * 10_000 + index;
            rows.push(synced_line(key, content, state, font, seek, window, cx));
        }
        div()
            .type_px(font, font * LINE_HEIGHT)
            .bold()
            .on_children_prepainted(measure(&self.measured))
            .children(rows)
    }

    fn plain(lyrics: &Lyrics, font: f32) -> Div {
        div()
            .child(
                div()
                    .mb(u(24.))
                    .rounded(u(8.))
                    .bg(theme::black(0.2))
                    .px(u(16.))
                    .py(u(12.))
                    .type_sm()
                    .text_color(theme::white(0.8))
                    .child(t("lyrics.unsyncedHint")),
            )
            .child(
                div()
                    .type_px(font, font * 1.4)
                    .semibold()
                    .text_color(theme::white(0.9))
                    .children(
                        lyrics
                            .lines
                            .iter()
                            .map(|line| div().min_h(u(font * 1.4)).child(line.text.clone())),
                    ),
            )
    }

    /// The pill that ends the pause after scrolling by hand.
    fn back_button(window: &mut Window, cx: &mut Context<Self>) -> Div {
        let state = Interaction::new("lyrics-back", window, cx);
        let button = state
            .track(div().id("lyrics-back"))
            .role(Role::Button)
            .relative()
            .px(u(16.))
            .py(u(8.))
            .type_sm()
            .bold()
            .text_color(theme::black(1.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.resume = None;
                this.target = None;
                cx.notify();
            }))
            .child(
                musify_ui::button::scaled_layer(state.scale(1.05, 1.05))
                    .rounded_full()
                    .bg(theme::text())
                    .shadow(theme::shadow_xl()),
            )
            .child(div().relative().child(t("lyrics.backToCurrent")))
            .children(state.ring(18., cx));
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(u(16.))
            .flex()
            .justify_center()
            .child(button)
    }

    fn content(
        &mut self,
        track: &Track,
        lyrics: &Lyrics,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let synced = lyrics.synced;
        let lines = if synced {
            self.synced(track, lyrics, line_font(width), window, cx)
        } else {
            Self::plain(lyrics, plain_font(width))
        };
        let column = div()
            .w_full()
            .max_w(u(COLUMN))
            .mx_auto()
            .px(u(32.))
            .pt(u(TOP))
            // So that the last line can reach the place of the active one.
            .pb(window.viewport_size().height * 0.7)
            .child(lines);
        // As wide as the area: the wheel counts beside the column too.
        let wheel = div()
            .w_full()
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                // Ctrl with the wheel zooms.
                if !event.modifiers.control {
                    this.pause(cx);
                }
            }))
            .child(column);

        let edge = |from: Hsla, to: Hsla| {
            let gutter = if self.scroll.overflows() {
                SCROLLBAR
            } else {
                0.
            };
            div()
                .absolute()
                .left_0()
                .right(u(gutter))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(from, 0.),
                    linear_color_stop(to, 1.),
                ))
        };
        let fades = self.backdrop.map(|(top, bottom)| {
            [
                edge(top, top.opacity(0.)).top_0().h(u(16.)),
                edge(bottom.opacity(0.), bottom).bottom_0().h(u(24.)),
            ]
        });
        let back = (synced && self.resume.is_some()).then(|| Self::back_button(window, cx));

        div()
            .relative()
            .size_full()
            .child(scroll_area("lyrics-scroller", &self.scroll).child(wheel))
            .children(fades.into_iter().flatten())
            .children(back)
    }
}

impl Render for LyricsLines {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The size of the letters follows the width of this view, not that of the window.
        let area = Probe::new("lyrics-width", window, cx);
        let root = div()
            .id("lyrics-lines")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // Pressing on the scrollbar is scrolling by hand.
                if this.scroll.overflows() && event.position.x >= this.scroll.viewport().right() {
                    this.pause(cx);
                }
            }))
            .child(area.watch());
        let Some(track) = cx.player().track().cloned() else {
            return root;
        };
        self.show(&track.id);

        let query = lyrics(&track, cx);
        if query.data.is_none() && query.failed().is_none() {
            return root.child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(u(12.))
                    .text_color(theme::white(0.7))
                    .child(Spinner::new(28.))
                    .child(div().type_sm().child(t("lyrics.loading"))),
            );
        }
        let found = query.data.clone();
        let Some(lyrics) = found.as_deref().and_then(|found| found.lyrics.as_ref()) else {
            let instrumental = found.as_ref().is_some_and(|found| found.instrumental);
            let (title, hint) = if instrumental {
                ("lyrics.instrumental", None)
            } else {
                ("lyrics.none", Some(t("lyrics.noneHint")))
            };
            return root.child(empty_state(t(title), hint));
        };

        let zoom = upx(1., window) / px(1.);
        let mut width = area.bounds().size.width / px(1.) / zoom;
        if width <= 0. {
            width = crate::shell::main_width(window, cx);
        }
        if self.scroll.overflows() {
            width -= SCROLLBAR;
        }
        let content = self.content(&track, lyrics, width, window, cx);
        root.child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_font_follows_the_width_within_limits() {
        assert_eq!(line_font(100.), 22.);
        assert!((line_font(568.) - 32.576).abs() < 0.001);
        assert_eq!(line_font(2000.), 44.);
        assert_eq!(plain_font(100.), 18.);
        assert_eq!(plain_font(2000.), 28.);
    }
}
