//! Musify's design system for GPUI: colors and type, icons, controls, menus and dialogs, scrolling
//! and pictures. It knows nothing about servers or the player; the pages live in the app.
//!
//! All sizes are written in the pixels of the design and passed through [`u`], so the zoom of the
//! interface scales everything.

pub mod assets;
pub mod button;
pub mod controls;
pub mod dialog;
pub mod drag;
pub mod field;
mod icon;
mod icon_names;
pub mod images;
pub mod menu;
pub mod motion;
pub mod overlay;
pub mod scroll;
pub mod text;
pub mod theme;
pub mod toast;
pub mod tooltip;
pub mod virtual_rows;

pub use button::{Button, ButtonSize, ButtonVariant, IconButton};
pub use controls::{Choice, ProgressRing, RangeSlider, Segmented, Slider, Spinner, Switch};
pub use dialog::{Confirm, Dialog, close_dialog, confirm, open_dialog};
pub use drag::{DragArea, DragEvent, DragPhase};
pub use field::{InputEvent, InputState, TextField, TextInput, text_input};
pub use icon::{IconElement, icon};
pub use icon_names::Icon;
pub use images::{ImageKey, ImageState, Images, picture, picture_px};
pub use menu::{Menu, MenuItem, Select, close_menu, open_menu, open_popover, select};
pub use motion::{Interaction, transition, transition_to};
pub use overlay::{Anchor, Probe};
pub use scroll::{Scroll, scroll_area, sticky};
pub use text::{Marquee, TypeExt};
pub use theme::{Accent, ThemeExt, mix, u, upx};
pub use toast::{toast, toast_error};
pub use tooltip::TooltipExt;
pub use virtual_rows::virtual_rows;
