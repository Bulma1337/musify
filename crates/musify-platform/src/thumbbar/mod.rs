//! The media buttons in the taskbar's preview of the window: favorite, previous, play/pause, next.

mod glyphs;
mod win;

use std::marker::PhantomData;
use std::rc::Rc;

use glyphs::Glyph;

/// Command id of the first button (`WM_COMMAND`); the others follow.
const FIRST_ID: u32 = 0x7A00;
/// Tooltip buffer of a thumbnail button, including the terminating NUL.
const TIP_LEN: usize = 260;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbButton {
    Like,
    Previous,
    Toggle,
    Next,
}

impl ThumbButton {
    const ALL: [Self; 4] = [Self::Like, Self::Previous, Self::Toggle, Self::Next];

    fn id(self) -> u32 {
        FIRST_ID + self as u32
    }

    fn from_id(id: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.id() == id)
    }

    fn glyph(self, playing: bool, liked: bool) -> Glyph {
        match self {
            Self::Like if liked => Glyph::HeartFilled,
            Self::Like => Glyph::Heart,
            Self::Previous => Glyph::SkipBack,
            Self::Toggle if playing => Glyph::Pause,
            Self::Toggle => Glyph::Play,
            Self::Next => Glyph::SkipForward,
        }
    }
}

/// Tooltips in the language of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbLabels {
    pub like: String,
    pub unlike: String,
    pub play: String,
    pub pause: String,
    pub previous: String,
    pub next: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbState {
    pub playing: bool,
    pub liked: bool,
    /// All buttons work once a track is loaded, and none before.
    pub has_track: bool,
    pub labels: ThumbLabels,
}

/// The buttons of one window. Belongs to the window's thread.
pub struct ThumbBar {
    window: isize,
    /// The state behind it is thread-local, so the handle must not leave the thread.
    _thread: PhantomData<*const ()>,
}

impl ThumbBar {
    /// `window` is the raw window handle; `on_click` is called on the window's thread.
    pub fn new(window: isize, on_click: impl Fn(ThumbButton) + 'static) -> Self {
        win::install(window, Rc::new(on_click));
        Self {
            window,
            _thread: PhantomData,
        }
    }

    pub fn update(&mut self, state: &ThumbState) {
        win::set_state(self.window, Some(state.clone()));
    }

    /// Hides the buttons (signed out).
    pub fn clear(&mut self) {
        win::set_state(self.window, None);
    }
}

impl Drop for ThumbBar {
    fn drop(&mut self) {
        win::remove(self.window);
    }
}

/// How a button looks for a state.
#[derive(Debug, PartialEq)]
struct ButtonView<'a> {
    button: ThumbButton,
    glyph: Glyph,
    tooltip: &'a str,
    enabled: bool,
    hidden: bool,
}

/// The buttons for a state; without one (signed out) they are hidden.
fn button_views(state: Option<&ThumbState>) -> [ButtonView<'_>; 4] {
    ThumbButton::ALL.map(|button| {
        let Some(s) = state else {
            return ButtonView {
                button,
                glyph: button.glyph(false, false),
                tooltip: "",
                enabled: false,
                hidden: true,
            };
        };
        let labels = &s.labels;
        let tooltip = match button {
            ThumbButton::Like if s.liked => &labels.unlike,
            ThumbButton::Like => &labels.like,
            ThumbButton::Previous => &labels.previous,
            ThumbButton::Toggle if s.playing => &labels.pause,
            ThumbButton::Toggle => &labels.play,
            ThumbButton::Next => &labels.next,
        };
        ButtonView {
            button,
            glyph: button.glyph(s.playing, s.liked),
            tooltip,
            enabled: s.has_track,
            hidden: false,
        }
    })
}

/// A tooltip as a NUL-terminated UTF-16 buffer, cut to fit without splitting a surrogate pair.
fn tooltip_utf16(text: &str) -> [u16; TIP_LEN] {
    let mut buffer = [0; TIP_LEN];
    let mut len = 0;
    for c in text.chars() {
        let mut units = [0; 2];
        let units = c.encode_utf16(&mut units);
        if len + units.len() >= TIP_LEN {
            break;
        }
        buffer[len..len + units.len()].copy_from_slice(units);
        len += units.len();
    }
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(playing: bool, liked: bool, has_track: bool) -> ThumbState {
        ThumbState {
            playing,
            liked,
            has_track,
            labels: ThumbLabels {
                like: "Add to favorites".into(),
                unlike: "Remove from favorites".into(),
                play: "Play".into(),
                pause: "Pause".into(),
                previous: "Previous".into(),
                next: "Next".into(),
            },
        }
    }

    #[test]
    fn button_ids_round_trip() {
        for button in ThumbButton::ALL {
            assert_eq!(ThumbButton::from_id(button.id()), Some(button));
            assert!(button.id() <= 0xFFFF, "fits the low word of WM_COMMAND");
        }
        assert_eq!(ThumbButton::from_id(FIRST_ID + 4), None);
        assert_eq!(ThumbButton::from_id(0), None);
    }

    #[test]
    fn hidden_without_state() {
        for view in button_views(None) {
            assert!(view.hidden && !view.enabled);
        }
    }

    #[test]
    fn views_follow_play_and_favorite_state() {
        let paused = sample(false, false, true);
        let [like, previous, toggle, next] = button_views(Some(&paused));
        assert_eq!(
            (like.glyph, like.tooltip),
            (Glyph::Heart, "Add to favorites")
        );
        assert_eq!(
            (previous.glyph, previous.tooltip),
            (Glyph::SkipBack, "Previous")
        );
        assert_eq!((toggle.glyph, toggle.tooltip), (Glyph::Play, "Play"));
        assert_eq!((next.glyph, next.tooltip), (Glyph::SkipForward, "Next"));
        assert!(like.enabled && previous.enabled && toggle.enabled && next.enabled);

        let playing = sample(true, true, true);
        let [like, _, toggle, _] = button_views(Some(&playing));
        assert_eq!(
            (like.glyph, like.tooltip),
            (Glyph::HeartFilled, "Remove from favorites")
        );
        assert_eq!((toggle.glyph, toggle.tooltip), (Glyph::Pause, "Pause"));
    }

    #[test]
    fn nothing_loaded_disables_everything() {
        let idle = sample(false, false, false);
        for view in button_views(Some(&idle)) {
            assert!(!view.enabled && !view.hidden);
        }
    }

    #[test]
    fn tooltips_are_nul_terminated_and_cut() {
        let tip = tooltip_utf16("Nächster");
        let expected: Vec<u16> = "Nächster".encode_utf16().collect();
        assert_eq!(&tip[..expected.len()], expected.as_slice());
        assert_eq!(tip[expected.len()], 0);

        let long = "x".repeat(400);
        let tip = tooltip_utf16(&long);
        assert_eq!(tip[TIP_LEN - 2], u16::from(b'x'));
        assert_eq!(tip[TIP_LEN - 1], 0);

        // A character outside the BMP that would not fit whole is left out.
        let edge = format!("{}🎵", "x".repeat(TIP_LEN - 2));
        let tip = tooltip_utf16(&edge);
        assert_eq!(tip[TIP_LEN - 2], 0);
    }
}
