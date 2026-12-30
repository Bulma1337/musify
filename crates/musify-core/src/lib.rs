//! Musify without its windows: everything here is plain Rust that can be tested without a screen.

pub mod color;
pub mod cover_match;
pub mod custom_covers;
pub mod equalizer;
pub mod genre_color;
pub mod greeting;
pub mod html_text;
pub mod http;
pub mod i18n;
pub mod io;
pub mod layout;
pub mod library;
pub mod lyrics;
pub mod model;
pub mod network;
pub mod network_format;
pub mod paths;
pub mod persist;
pub mod player;
pub mod player_shuffle;
pub mod provider;
pub mod public_covers;
pub mod quality;
pub mod registry;
pub mod reorder;
pub mod search;
pub mod secrets;
pub mod session;
pub mod settings;
pub mod signal_path;
pub mod starred;
pub mod subsonic;
#[cfg(test)]
mod testing;
