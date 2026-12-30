//! The pages of the main view.

mod album;
mod album_grid;
mod artist;
mod auto_playlist;
mod connect;
mod downloads;
mod equalizer;
mod genre;
mod home;
mod liked;
mod lyrics;
mod playlist;
mod recap;
mod search;
mod settings;
mod stats;

use gpui::prelude::*;
use gpui::{AnyView, App, Window};

use crate::state::Route;

use album::AlbumPage;
pub use connect::ConnectServer;
pub use lyrics::{LyricsLines, LyricsPreview};

/// Makes the page of a route. It lives as long as it can be returned to.
pub fn open(route: &Route, window: &mut Window, cx: &mut App) -> AnyView {
    match route.clone() {
        Route::Album(id) => cx.new(|cx| AlbumPage::new(id, cx)).into(),
        Route::Home => cx.new(home::HomePage::new).into(),
        Route::Search(_) => cx.new(search::SearchPage::new).into(),
        Route::Lyrics => cx.new(lyrics::LyricsPage::new).into(),
        Route::Artist(id) => cx.new(|cx| artist::ArtistPage::new(id, cx)).into(),
        Route::Playlist(id) => cx
            .new(|cx| playlist::PlaylistPage::new(id, window, cx))
            .into(),
        Route::Liked => cx.new(liked::LikedPage::new).into(),
        Route::Genre(name) => cx.new(|cx| genre::GenrePage::new(name, cx)).into(),
        Route::Stats => cx.new(stats::StatsPage::new).into(),
        Route::Auto(slug) => cx
            .new(|cx| auto_playlist::AutoPlaylistPage::new(slug, cx))
            .into(),
        Route::Recap(year) => cx.new(|cx| recap::RecapPage::new(year, cx)).into(),
        Route::Downloads => cx.new(downloads::DownloadsPage::new).into(),
        Route::Albums(kind) => cx.new(|cx| album_grid::AlbumGridPage::new(kind, cx)).into(),
        Route::Settings => cx.new(|cx| settings::SettingsPage::new(window, cx)).into(),
        Route::Equalizer => cx
            .new(|cx| equalizer::EqualizerPage::new(window, cx))
            .into(),
    }
}
