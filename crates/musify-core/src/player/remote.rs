//! Requests to the server for the player. They block: run them on an I/O thread.

use crate::model::{ArtistRef, RandomOptions, SavedPlayQueue, Track, Tracks};
use crate::provider::{MusicProvider, Result};

const AUTOPLAY_TRACKS: u32 = 25;
const SHUFFLE_PLUS_TRACKS: u32 = 15;
const TOP_TRACKS: u32 = 20;
const ARTIST_ALBUMS: usize = 10;

/// Tracks to go on with after `track`: similar ones, or random ones of its genre.
pub fn autoplay(provider: &dyn MusicProvider, track: &Track) -> Result<Tracks> {
    if provider.capabilities().similar_tracks {
        let similar = provider.similar_tracks(&track.id, AUTOPLAY_TRACKS)?;
        if !similar.is_empty() {
            return Ok(similar);
        }
    }
    provider.random_tracks(&RandomOptions {
        size: Some(AUTOPLAY_TRACKS),
        genre: track.genres.first().cloned(),
        ..RandomOptions::default()
    })
}

/// Recommendations for Shuffle+, from a few tracks of the context.
pub fn shuffle_plus(provider: &dyn MusicProvider, seeds: &Tracks) -> Tracks {
    seeds
        .iter()
        .filter_map(|seed| provider.similar_tracks(&seed.id, SHUFFLE_PLUS_TRACKS).ok())
        .flatten()
        .collect()
}

/// What the play button of an artist plays: the top tracks if the server knows them, otherwise the
/// tracks of the newest albums.
pub fn artist_tracks(provider: &dyn MusicProvider, id: &str, name: &str) -> Result<Tracks> {
    if provider.capabilities().top_tracks {
        let artist = ArtistRef {
            id: Some(id.to_owned()),
            name: name.to_owned(),
        };
        let top = provider.top_tracks(&artist, TOP_TRACKS)?;
        if !top.is_empty() {
            return Ok(top);
        }
    }
    let mut tracks = Vec::new();
    for album in provider.artist(id)?.albums.iter().take(ARTIST_ALBUMS) {
        tracks.extend(provider.album(&album.id)?.tracks);
    }
    Ok(tracks)
}

/// The queue saved on the server, by this or another device.
pub fn saved_queue(provider: &dyn MusicProvider) -> Option<SavedPlayQueue> {
    if !provider.capabilities().play_queue_sync || provider.is_offline() {
        return None;
    }
    let result = provider.play_queue();
    result.unwrap_or_else(|e| {
        log::info!("the saved queue could not be loaded: {e}");
        None
    })
}
