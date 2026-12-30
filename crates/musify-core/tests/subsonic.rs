//! The Subsonic adapter against a small stand-in server.

mod support;

use std::collections::HashMap;
use std::net::TcpListener;
use std::sync::Arc;

use md5::{Digest as _, Md5};
use musify_audio::api::{TimeOffsetParam, TimeOffsetUnit};
use musify_core::model::{
    AlbumListOptions, AlbumListType, ArtistRef, AudioFormat, AuthMode, LyricLine, LyricWord,
    Lyrics, LyricsSource, PlaybackEvent, PlaylistReorder, ReleaseType, SavedPlayQueue,
    SearchLimits, ServerConfig, ServerKind, StarrableKind, StreamQuality, Track,
};
use musify_core::provider::{
    ErrorKind, LoginInput, MusicProvider, PlaylistChanges, ProviderFactory, ServerProbe,
};
use musify_core::subsonic::SubsonicFactory;
use serde_json::{Value, json};
use support::{MockServer, Reply};
use url::Url;

// --- Helpers -------------------------------------------------------------------------------------

/// A successful envelope; `meta` replaces status fields, `body` is the payload next to them.
fn envelope(body: Value, meta: Value) -> Value {
    let mut response = json!({
        "status": "ok", "version": "1.16.1", "type": "navidrome",
        "serverVersion": "0.55.0", "openSubsonic": true,
    });
    if let Some(fields) = response.as_object_mut() {
        for extra in [meta, body] {
            if let Value::Object(extra) = extra {
                fields.extend(extra);
            }
        }
    }
    json!({ "subsonic-response": response })
}

fn ok(body: Value) -> Reply {
    Reply::json(envelope(body, json!({})))
}

fn failed(code: i64) -> Reply {
    Reply::json(json!({"subsonic-response": {
        "status": "failed", "version": "1.16.1", "error": {"code": code, "message": "failed"},
    }}))
}

fn answer(mock: &MockServer, body: Value) {
    mock.respond(move |_| ok(body.clone()));
}

fn config(url: &str) -> ServerConfig {
    ServerConfig {
        id: "srv1".to_owned(),
        kind: ServerKind::Subsonic,
        name: "Test".to_owned(),
        url: url.to_owned(),
        username: "bob".to_owned(),
        user_id: None,
        server_type: None,
        server_version: None,
        allow_insecure_tls: None,
        auth_mode: Some(AuthMode::Token),
        added_at: "2025-01-01T00:00:00Z".to_owned(),
    }
}

struct Setup {
    software: &'static str,
    extensions: Value,
    auth_mode: AuthMode,
    username: &'static str,
    secret: &'static str,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            software: "navidrome",
            extensions: json!([]),
            auth_mode: AuthMode::Token,
            username: "bob",
            secret: "pw",
        }
    }
}

/// A provider connected to its own server, with the requests of connecting forgotten.
fn connect(setup: Setup) -> (MockServer, Arc<dyn MusicProvider>) {
    let mock = MockServer::start();
    let (software, extensions) = (setup.software, setup.extensions);
    mock.respond(move |call| {
        if call.endpoint == "getOpenSubsonicExtensions" {
            ok(json!({ "openSubsonicExtensions": extensions }))
        } else {
            Reply::json(envelope(json!({}), json!({ "type": software })))
        }
    });
    let server = ServerConfig {
        auth_mode: Some(setup.auth_mode),
        username: setup.username.to_owned(),
        ..config(&mock.url)
    };
    let provider = SubsonicFactory
        .connect(&server, setup.secret)
        .expect("connects");
    mock.clear();
    (mock, provider)
}

fn with_extensions(extensions: Value) -> (MockServer, Arc<dyn MusicProvider>) {
    connect(Setup {
        extensions,
        ..Setup::default()
    })
}

fn song() -> Track {
    Track {
        id: "t1".to_owned(),
        server_id: "srv1".to_owned(),
        title: "Song".to_owned(),
        artists: vec![ArtistRef {
            id: Some("ar1".to_owned()),
            name: "A".to_owned(),
        }],
        artist_line: "A".to_owned(),
        format: AudioFormat {
            container: Some("flac".to_owned()),
            ..AudioFormat::default()
        },
        ..Track::default()
    }
}

fn tracks(ids: &[&str]) -> Vec<Arc<Track>> {
    ids.iter()
        .map(|id| {
            Arc::new(Track {
                id: (*id).to_owned(),
                ..Track::default()
            })
        })
        .collect()
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|id| (*id).to_owned()).collect()
}

fn quality(kbps: u32, format: Option<&'static str>) -> StreamQuality {
    StreamQuality {
        max_bit_rate_kbps: Some(kbps),
        format,
    }
}

/// Path and query of a media address.
fn parts(url: &str) -> (String, HashMap<String, String>) {
    let url = Url::parse(url).expect("a URL");
    let query = url.query_pairs().into_owned().collect();
    (url.path().to_owned(), query)
}

fn token(password: &str, salt: &str) -> String {
    Md5::digest(format!("{password}{salt}").as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// --- Probing, signing in, connecting -------------------------------------------------------------

#[test]
fn probe_recognizes_a_server_without_sending_credentials() {
    let mock = MockServer::start();
    mock.respond(|_| {
        Reply::json(json!({"subsonic-response": {
            "status": "failed", "error": {"code": 10, "message": "Missing parameter"},
        }}))
    });
    let found = SubsonicFactory.probe(&format!("{}/", mock.url));
    let expected = ServerProbe {
        kind: ServerKind::Subsonic,
        server_type: None,
        server_version: None,
        url: mock.url.clone(),
    };
    assert_eq!(found, Ok(Some(expected)));
    let call = mock.last_call();
    assert_eq!(call.path, "/rest/ping");
    assert_eq!(call.get("c"), Some("Musify"));
    assert_eq!(call.get("f"), Some("json"));
    for key in ["u", "t", "s", "p", "apiKey"] {
        assert!(!call.has(key), "{key}");
    }
}

#[test]
fn probe_reports_software_and_version() {
    let mock = MockServer::start();
    answer(&mock, json!({}));
    let found = SubsonicFactory.probe(&mock.url).expect("probed");
    let found = found.expect("a Subsonic server");
    assert_eq!(found.server_type.as_deref(), Some("navidrome"));
    assert_eq!(found.server_version.as_deref(), Some("0.55.0"));
}

#[test]
fn probe_answers_none_for_other_servers() {
    let mock = MockServer::start();
    assert_eq!(SubsonicFactory.probe(&mock.url), Ok(None));
    mock.respond(|_| Reply::text("<html></html>"));
    assert_eq!(SubsonicFactory.probe(&mock.url), Ok(None));
    mock.respond(|_| Reply::json(json!({"hello": "world"})));
    assert_eq!(SubsonicFactory.probe(&mock.url), Ok(None));
}

#[test]
fn probe_fails_when_nothing_listens() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        listener.local_addr().expect("the bound address").port()
    };
    let error = SubsonicFactory.probe(&format!("http://127.0.0.1:{port}"));
    assert_eq!(error.map_err(|e| e.kind), Err(ErrorKind::Network));
}

fn found(mock: &MockServer) -> ServerProbe {
    ServerProbe {
        kind: ServerKind::Subsonic,
        server_type: Some("navidrome".to_owned()),
        server_version: Some("0.55.0".to_owned()),
        url: mock.url.clone(),
    }
}

fn input(mock: &MockServer, username: &str, password: &str) -> LoginInput {
    LoginInput {
        url: mock.url.clone(),
        username: username.to_owned(),
        password: password.to_owned(),
        name: None,
    }
}

#[test]
fn login_with_token_auth() {
    let mock = MockServer::start();
    answer(&mock, json!({}));
    let result = SubsonicFactory
        .login(&input(&mock, " bob ", "sesame"), &found(&mock))
        .expect("signed in");
    assert_eq!(result.secret, "sesame");
    let server = result.server;
    let host = mock.url.trim_start_matches("http://");
    assert_eq!(server.name, format!("Navidrome ({host})"));
    assert_eq!(server.kind, ServerKind::Subsonic);
    assert_eq!(server.url, mock.url);
    assert_eq!(server.username, "bob");
    assert_eq!(server.server_type.as_deref(), Some("navidrome"));
    assert_eq!(server.auth_mode, Some(AuthMode::Token));
    assert!(!server.id.is_empty() && !server.added_at.is_empty());

    let call = mock.last_call();
    assert_eq!(call.get("u"), Some("bob"));
    let salt = call.get("s").expect("a salt");
    assert_eq!(call.get("t"), Some(token("sesame", salt).as_str()));
    assert_eq!(call.get("v"), Some("1.16.1"));
    assert_eq!(call.get("c"), Some("Musify"));
    assert_eq!(call.get("f"), Some("json"));
}

#[test]
fn login_with_a_wrong_password() {
    let mock = MockServer::start();
    mock.respond(|_| failed(40));
    let error = SubsonicFactory
        .login(&input(&mock, "bob", "x"), &found(&mock))
        .err()
        .expect("refused");
    assert_eq!((error.kind, error.code), (ErrorKind::Auth, Some(40)));
    assert_eq!(mock.calls().len(), 1);
}

#[test]
fn login_falls_back_to_password_auth() {
    let mock = MockServer::start();
    mock.respond(|call| {
        if call.has("t") {
            failed(41)
        } else {
            ok(json!({}))
        }
    });
    let result = SubsonicFactory
        .login(&input(&mock, "bob", "pä"), &found(&mock))
        .expect("signed in");
    assert_eq!(result.server.auth_mode, Some(AuthMode::Password));
    assert_eq!(mock.calls().len(), 2);
    let last = mock.last_call();
    assert_eq!(last.get("p"), Some("enc:70c3a4"));
    assert!(!last.has("t"));
}

#[test]
fn an_empty_username_means_an_api_key() {
    let mock = MockServer::start();
    answer(&mock, json!({}));
    let login = LoginInput {
        name: Some("Mine".to_owned()),
        ..input(&mock, "", "KEY")
    };
    let result = SubsonicFactory
        .login(&login, &found(&mock))
        .expect("signed in");
    assert_eq!(result.server.auth_mode, Some(AuthMode::ApiKey));
    assert_eq!(result.server.username, "");
    assert_eq!(result.server.name, "Mine");
    let call = mock.last_call();
    assert_eq!(call.get("apiKey"), Some("KEY"));
    assert!(!call.has("u"));
}

#[test]
fn capabilities_follow_the_extensions() {
    let (_mock, provider) = with_extensions(json!([
        {"name": "songLyrics", "versions": [1, 2]},
        {"name": "transcodeOffset", "versions": [1]},
    ]));
    let capabilities = provider.capabilities();
    assert!(capabilities.lyrics && capabilities.synced_lyrics);
    assert!(capabilities.word_synced_lyrics && capabilities.transcode_offset);
    assert!(capabilities.play_queue_sync && capabilities.ratings);
    assert_eq!(capabilities.playlist_reorder, PlaylistReorder::Replace);
    assert_eq!(provider.server().id, "srv1");
    assert!(!provider.is_offline());
}

#[test]
fn legacy_servers_are_not_asked_for_extensions() {
    let mock = MockServer::start();
    mock.respond(|_| {
        let meta = json!({"openSubsonic": false, "type": "airsonic"});
        Reply::json(envelope(json!({}), meta))
    });
    let provider = SubsonicFactory
        .connect(&config(&mock.url), "pw")
        .expect("connects");
    let capabilities = provider.capabilities();
    assert!(!capabilities.synced_lyrics && !capabilities.word_synced_lyrics);
    assert!(!capabilities.transcode_offset);
    assert_eq!(capabilities.playlist_reorder, PlaylistReorder::RemoveAdd);
    let endpoints: Vec<String> = mock.calls().into_iter().map(|c| c.endpoint).collect();
    assert_eq!(endpoints, ["ping"]);
}

#[test]
fn failing_extensions_do_not_stop_connecting() {
    let mock = MockServer::start();
    mock.respond(|call| {
        if call.endpoint == "ping" {
            ok(json!({}))
        } else {
            Reply::status(500)
        }
    });
    let provider = SubsonicFactory
        .connect(&config(&mock.url), "pw")
        .expect("connects");
    assert!(!provider.capabilities().synced_lyrics);
}

// --- Mapping and browsing ------------------------------------------------------------------------

#[test]
fn albums_with_disc_titles_and_release_types() {
    let (mock, provider) = connect(Setup::default());
    mock.respond(|_| Reply::text(include_str!("fixtures/subsonic/album.json")));
    let detail = provider.album("al1").expect("an album");
    assert_eq!(mock.last_call().get("id"), Some("al1"));
    let album = &detail.album;
    assert_eq!(album.server_id, "srv1");
    assert_eq!(album.artists, song().artists);
    assert_eq!(album.artist_line, "A");
    assert_eq!(album.duration_ms, 200_000);
    assert_eq!(album.added_at.as_deref(), Some("2024-01-01T00:00:00Z"));
    assert_eq!(album.release_type, Some(ReleaseType::Ep));
    assert_eq!(detail.disc_titles, [(1, "First".to_owned())]);
    assert_eq!(detail.tracks.len(), 1);
    assert_eq!(detail.tracks[0].server_id, "srv1");
    assert_eq!(detail.tracks[0].duration_ms, 200_500);
}

#[test]
fn compilations_are_marked_by_the_flag() {
    let (mock, provider) = connect(Setup::default());
    answer(
        &mock,
        json!({"albumList2": {"album": [
            {"id": "a", "name": "VA", "isCompilation": true, "releaseTypes": ["album"]},
        ]}}),
    );
    let albums = provider
        .album_list(AlbumListType::Random, &AlbumListOptions::default())
        .expect("albums");
    assert_eq!(albums[0].release_type, Some(ReleaseType::Compilation));
}

#[test]
fn odd_shapes_do_not_lose_the_list() {
    let (mock, provider) = connect(Setup::default());
    mock.respond(|_| Reply::text(include_str!("fixtures/subsonic/lenient_search.json")));
    let found = provider
        .search("x", SearchLimits::default())
        .expect("results");

    assert_eq!(found.artists.len(), 1);
    assert_eq!(found.artists[0].id, "7");
    assert_eq!(found.artists[0].album_count, Some(2));

    assert_eq!(found.albums.len(), 2);
    let album = &found.albums[0];
    assert_eq!(album.name, "Only a title");
    assert_eq!((album.track_count, album.duration_ms), (3, 60_000));
    assert_eq!(album.year, Some(1999));
    assert_eq!(album.release_type, Some(ReleaseType::Single));
    assert_eq!(album.genres, ["Rock"]);

    let track = &found.tracks[0];
    assert_eq!(track.id, "42");
    assert_eq!(track.duration_ms, 1500);
    assert_eq!(track.track_number, Some(4));
    assert_eq!(track.format.size_bytes, Some(10));
    assert_eq!(track.rating, Some(3));
    assert_eq!(track.replay_gain.and_then(|g| g.track_gain), Some(-3.5));
    assert_eq!(track.artist_line, "One");
}

#[test]
fn album_list_types_have_their_wire_names() {
    let (mock, provider) = connect(Setup::default());
    answer(&mock, json!({"albumList2": {"album": []}}));
    for (kind, wire) in [
        (AlbumListType::RecentlyPlayed, "recent"),
        (AlbumListType::RecentlyAdded, "newest"),
        (AlbumListType::MostPlayed, "frequent"),
        (AlbumListType::Random, "random"),
        (AlbumListType::Starred, "starred"),
        (AlbumListType::AlphabeticalByName, "alphabeticalByName"),
        (AlbumListType::AlphabeticalByArtist, "alphabeticalByArtist"),
        (AlbumListType::HighestRated, "highest"),
    ] {
        let albums = provider.album_list(kind, &AlbumListOptions::default());
        assert_eq!(albums, Ok(Vec::new()));
        let call = mock.last_call();
        assert_eq!(call.endpoint, "getAlbumList2");
        assert_eq!(call.get("type"), Some(wire));
        assert_eq!(call.get("size"), Some("50"));
        for key in ["genre", "fromYear", "toYear", "offset"] {
            assert!(!call.has(key), "{key}");
        }
    }
}

#[test]
fn album_list_passes_years_genre_and_a_capped_size() {
    let (mock, provider) = connect(Setup::default());
    answer(&mock, json!({"albumList2": {}}));
    let options = AlbumListOptions {
        size: Some(9999),
        offset: Some(10),
        genre: None,
        from_year: Some(1990),
        to_year: Some(1999),
    };
    provider
        .album_list(AlbumListType::ByYear, &options)
        .expect("albums");
    let call = mock.last_call();
    assert_eq!(call.get("type"), Some("byYear"));
    assert_eq!(call.get("fromYear"), Some("1990"));
    assert_eq!(call.get("toYear"), Some("1999"));
    assert_eq!(call.get("size"), Some("500"));
    assert_eq!(call.get("offset"), Some("10"));

    let options = AlbumListOptions {
        genre: Some("Rock".to_owned()),
        ..AlbumListOptions::default()
    };
    provider
        .album_list(AlbumListType::ByGenre, &options)
        .expect("albums");
    assert_eq!(mock.last_call().get("genre"), Some("Rock"));
}

#[test]
fn artists_are_flattened_from_their_indexes() {
    let (mock, provider) = connect(Setup::default());
    answer(
        &mock,
        json!({"artists": {"index": [
            {"artist": [{"id": "1", "name": "A", "albumCount": 2}]},
            {"artist": [{"id": "2", "name": "B", "starred": "x"}]},
        ]}}),
    );
    let artists = provider.artists().expect("artists");
    let ids: Vec<&str> = artists.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["1", "2"]);
    assert!(artists[1].starred);
}

#[test]
fn artist_info_keeps_only_artists_with_albums_of_their_own() {
    let (mock, provider) = connect(Setup::default());
    answer(&mock, json!({"artistInfo2": {}}));
    assert_eq!(provider.artist_info("1"), Ok(None));

    answer(
        &mock,
        json!({"artistInfo2": {"biography": "bio", "similarArtist": [{"id": "2", "name": "B"}]}}),
    );
    let info = provider.artist_info("1").expect("answered").expect("info");
    assert_eq!(info.biography.as_deref(), Some("bio"));
    assert_eq!(info.similar_artists[0].id, "2");

    // No guests on other artists' tracks, no songwriters.
    answer(
        &mock,
        json!({"artistInfo2": {"similarArtist": [
            {"id": "3", "name": "Guest on a track", "roles": ["artist", "maincredit"], "albumCount": 0},
            {"id": "8", "name": "Guest", "roles": ["artist", "composer"], "albumCount": 1},
            {"id": "4", "name": "Songwriter only", "roles": ["composer", "lyricist"]},
            {"id": "5", "name": "Album artist", "roles": ["albumartist"], "albumCount": 2},
            {"id": "6", "name": "Old server, no albums", "albumCount": 0},
            {"id": "7", "name": "Old server", "albumCount": 1},
        ]}}),
    );
    let info = provider.artist_info("1").expect("answered").expect("info");
    let ids: Vec<&str> = info.similar_artists.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["5", "7"]);
}

#[test]
fn top_tracks_are_asked_by_name_and_genres_are_mapped() {
    let (mock, provider) = connect(Setup::default());
    answer(&mock, json!({"topSongs": {"song": [{"id": "t1"}]}}));
    let top = provider
        .top_tracks(&song().artists[0], 20)
        .expect("top tracks");
    assert_eq!(top.len(), 1);
    let call = mock.last_call();
    assert_eq!(call.get("artist"), Some("A"));
    assert_eq!(call.get("count"), Some("20"));

    answer(
        &mock,
        json!({"genres": {"genre": [{"value": "Rock", "songCount": 3, "albumCount": 1}]}}),
    );
    let genres = provider.genres().expect("genres");
    assert_eq!(genres[0].name, "Rock");
    assert_eq!(
        (genres[0].track_count, genres[0].album_count),
        (Some(3), Some(1))
    );
}

#[test]
fn search_passes_limits_and_one_offset() {
    let (mock, provider) = connect(Setup::default());
    answer(&mock, json!({"searchResult3": {"song": [{"id": "t1"}]}}));
    let limits = SearchLimits {
        tracks: Some(5),
        offset: Some(10),
        ..SearchLimits::default()
    };
    let found = provider.search("a b&c", limits).expect("results");
    assert_eq!(found.tracks.len(), 1);
    assert!(found.albums.is_empty() && found.artists.is_empty());
    let call = mock.last_call();
    assert_eq!(call.get("query"), Some("a b&c"));
    assert_eq!(call.get("songCount"), Some("5"));
    assert_eq!(call.get("songOffset"), Some("10"));
    assert_eq!(call.get("albumOffset"), Some("10"));
    assert_eq!(call.get("artistCount"), Some("20"));
}

// --- Playlists -----------------------------------------------------------------------------------

#[test]
fn navidrome_replaces_the_order_in_one_call() {
    let (mock, provider) = connect(Setup::default());
    answer(&mock, json!({"playlist": {"id": "p1", "name": "x"}}));
    provider
        .reorder_playlist("p1", &tracks(&["c", "a", "b"]))
        .expect("reordered");
    assert_eq!(mock.calls().len(), 1);
    let call = mock.last_call();
    assert_eq!(call.endpoint, "createPlaylist");
    assert_eq!(call.get("playlistId"), Some("p1"));
    assert_eq!(call.all("songId"), ["c", "a", "b"]);
    assert!(!call.has("name"));
}

#[test]
fn other_servers_remove_all_and_add_in_order() {
    let (mock, provider) = connect(Setup {
        software: "gonic",
        ..Setup::default()
    });
    answer(&mock, json!({}));
    provider
        .reorder_playlist("p1", &tracks(&["b", "c", "a"]))
        .expect("reordered");
    assert_eq!(mock.calls().len(), 1);
    let call = mock.last_call();
    assert_eq!(call.endpoint, "updatePlaylist");
    assert_eq!(call.get("playlistId"), Some("p1"));
    assert_eq!(call.all("songIndexToRemove"), ["0", "1", "2"]);
    assert_eq!(call.all("songIdToAdd"), ["b", "c", "a"]);
}

#[test]
fn long_id_lists_are_posted_only_with_form_post() {
    let names: Vec<String> = (0..250).map(|i| format!("t{i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let many = tracks(&names);

    let (mock, provider) = with_extensions(json!([{"name": "formPost", "versions": [1]}]));
    answer(&mock, json!({}));
    provider.reorder_playlist("p1", &many).expect("reordered");
    let call = mock.last_call();
    assert_eq!(call.method, "POST");
    assert_eq!(call.content_type, "application/x-www-form-urlencoded");
    assert_eq!(call.all("songId").len(), 250);
    assert!(call.has("t"));
    provider
        .reorder_playlist("p1", &many[..5])
        .expect("reordered");
    assert_eq!(mock.last_call().method, "GET");

    let (mock, provider) = connect(Setup::default());
    answer(&mock, json!({}));
    provider.reorder_playlist("p1", &many).expect("reordered");
    assert_eq!(mock.last_call().method, "GET");
}

#[test]
fn playlists_know_whether_they_can_be_edited() {
    let (mock, provider) = connect(Setup::default());
    let lists = json!({"playlists": {"playlist": [
        {"id": "1", "name": "mine", "owner": "bob", "songCount": 2, "duration": 10},
        {"id": "2", "name": "theirs", "owner": "eve", "public": true},
        {"id": "3", "name": "smart", "owner": "bob", "readonly": true},
    ]}});
    answer(&mock, lists.clone());
    let found = provider.playlists().expect("playlists");
    let read_only: Vec<bool> = found.iter().map(|p| p.read_only).collect();
    assert_eq!(read_only, [false, true, true]);
    assert_eq!((found[0].track_count, found[0].duration_ms), (2, 10_000));
    assert!(!found[0].public);

    // With an API key the user name is unknown, so only the server's own flag counts.
    let (mock, provider) = connect(Setup {
        auth_mode: AuthMode::ApiKey,
        username: "",
        ..Setup::default()
    });
    answer(&mock, lists);
    let found = provider.playlists().expect("playlists");
    let read_only: Vec<bool> = found.iter().map(|p| p.read_only).collect();
    assert_eq!(read_only, [false, false, true]);
}

#[test]
fn playlist_changes_send_their_parameters() {
    let (mock, provider) = connect(Setup::default());
    answer(&mock, json!({}));
    let changes = PlaylistChanges {
        name: Some("n".to_owned()),
        comment: None,
        public: Some(true),
    };
    provider.update_playlist("1", &changes).expect("updated");
    let call = mock.last_call();
    assert_eq!(call.get("playlistId"), Some("1"));
    assert_eq!(call.get("name"), Some("n"));
    assert_eq!(call.get("public"), Some("true"));
    assert!(!call.has("comment"));

    provider
        .remove_from_playlist("1", &[4, 2])
        .expect("removed");
    assert_eq!(mock.last_call().all("songIndexToRemove"), ["4", "2"]);
    provider
        .add_to_playlist("1", &ids(&["x", "y"]))
        .expect("added");
    assert_eq!(mock.last_call().all("songIdToAdd"), ["x", "y"]);

    mock.clear();
    provider.add_to_playlist("1", &[]).expect("nothing to add");
    provider
        .remove_from_playlist("1", &[])
        .expect("nothing to remove");
    assert!(mock.calls().is_empty());

    provider.delete_playlist("1").expect("deleted");
    assert_eq!(mock.last_call().endpoint, "deletePlaylist");
}

#[test]
fn playlists_are_read_and_created() {
    let (mock, provider) = connect(Setup::default());
    answer(
        &mock,
        json!({"playlist": {"id": "p1", "name": "x", "entry": [{"id": "a"}, {"id": "b"}]}}),
    );
    let detail = provider.playlist("p1").expect("a playlist");
    assert_eq!(detail.playlist.track_count, 2);
    assert_eq!(detail.tracks[1].id, "b");

    let created = provider
        .create_playlist("x", &ids(&["a", "b"]))
        .expect("created");
    assert_eq!(created.id, "p1");
    let call = mock.last_call();
    assert_eq!(call.get("name"), Some("x"));
    assert_eq!(call.all("songId"), ["a", "b"]);

    answer(&mock, json!({}));
    let error = provider.playlist("p1").map_err(|e| e.kind);
    assert_eq!(error, Err(ErrorKind::InvalidResponse));
}

// --- Lyrics --------------------------------------------------------------------------------------

fn line(start_ms: Option<i64>, text: &str) -> LyricLine {
    LyricLine {
        start_ms,
        text: text.to_owned(),
        words: None,
    }
}

#[test]
fn the_first_synced_lyrics_win_with_their_offset() {
    let (mock, provider) = with_extensions(json!([{"name": "songLyrics", "versions": [1]}]));
    answer(
        &mock,
        json!({"lyricsList": {"structuredLyrics": [
            {"lang": "eng", "synced": false, "line": [{"value": "plain"}]},
            {"lang": "xxx", "synced": true, "offset": -250, "line": [
                {"start": 1000, "value": "one"},
                {"start": 2500, "value": "  "},
            ]},
        ]}}),
    );
    let lyrics = provider.lyrics(&song());
    let call = mock.last_call();
    assert_eq!(call.endpoint, "getLyricsBySongId");
    assert!(!call.has("enhanced"));
    let expected = Lyrics {
        synced: true,
        // The server's -250 means "250 ms later".
        offset_ms: 250,
        source: LyricsSource::Server,
        language: None,
        lines: vec![line(Some(1000), "one"), line(Some(2500), "")],
    };
    assert_eq!(lyrics, Ok(Some(expected)));
}

#[test]
fn enhanced_lyrics_carry_word_timing() {
    let (mock, provider) = with_extensions(json!([{"name": "songLyrics", "versions": [1, 2]}]));
    answer(
        &mock,
        json!({"lyricsList": {"structuredLyrics": [{
            "lang": "deu",
            "synced": true,
            "line": [
                {"start": 0, "value": "Hello world",
                 "cueLine": [{"start": 0, "end": 400, "value": "Hello "}]},
                {"start": 1000, "value": "Bye"},
            ],
            "cueLine": [{"index": 1, "start": 1000, "end": 1200, "value": "Bye"}],
        }]}}),
    );
    let lyrics = provider.lyrics(&song()).expect("answered").expect("lyrics");
    assert_eq!(mock.last_call().get("enhanced"), Some("true"));
    assert_eq!(lyrics.language.as_deref(), Some("deu"));
    let word = |start_ms, end_ms, text: &str| LyricWord {
        start_ms,
        end_ms: Some(end_ms),
        text: text.to_owned(),
    };
    assert_eq!(lyrics.lines[0].words, Some(vec![word(0, 400, "Hello ")]));
    assert_eq!(lyrics.lines[1].words, Some(vec![word(1000, 1200, "Bye")]));
}

#[test]
fn no_lines_or_an_unknown_song_mean_no_lyrics() {
    let (mock, provider) = with_extensions(json!([{"name": "songLyrics", "versions": [1]}]));
    answer(
        &mock,
        json!({"lyricsList": {"structuredLyrics": [{"synced": true, "line": []}]}}),
    );
    assert_eq!(provider.lyrics(&song()), Ok(None));
    answer(&mock, json!({"lyricsList": {}}));
    assert_eq!(provider.lyrics(&song()), Ok(None));
    mock.respond(|_| failed(70));
    assert_eq!(provider.lyrics(&song()), Ok(None));
    mock.respond(|_| failed(0));
    let error = provider.lyrics(&song()).map_err(|e| e.kind);
    assert_eq!(error, Err(ErrorKind::Server));
}

#[test]
fn servers_without_the_extension_give_plain_lyrics() {
    let (mock, provider) = connect(Setup::default());
    answer(
        &mock,
        json!({"lyrics": {"value": "line one\r\n \nline two\n"}}),
    );
    let lyrics = provider.lyrics(&song());
    let call = mock.last_call();
    assert_eq!(call.endpoint, "getLyrics");
    assert_eq!(call.get("artist"), Some("A"));
    assert_eq!(call.get("title"), Some("Song"));
    let expected = Lyrics {
        synced: false,
        offset_ms: 0,
        source: LyricsSource::Server,
        language: None,
        lines: vec![
            line(None, "line one"),
            line(None, ""),
            line(None, "line two"),
        ],
    };
    assert_eq!(lyrics, Ok(Some(expected)));
    answer(&mock, json!({"lyrics": {}}));
    assert_eq!(provider.lyrics(&song()), Ok(None));
}

// --- Media ---------------------------------------------------------------------------------------

#[test]
fn original_streams_and_downloads_have_a_stable_cache_key() {
    let (_mock, provider) = connect(Setup::default());
    let original = StreamQuality::default();
    let stream = provider.stream_source(&song(), original).expect("a source");
    let (path, query) = parts(&stream.url);
    assert_eq!(path, "/rest/stream");
    assert_eq!(query["id"], "t1");
    assert_eq!(query["format"], "raw");
    assert_eq!(query["u"], "bob");
    assert_eq!(query["t"], token("pw", &query["s"]));
    assert!(!query.contains_key("f"));
    assert_eq!(stream.cache_key, "srv1:t1:raw:0");
    assert!(!stream.transcoded);
    assert_eq!(stream.container.as_deref(), Some("flac"));
    assert!(stream.headers.is_empty());
    assert_eq!(stream.time_offset, None);
    let again = provider.stream_source(&song(), original).expect("a source");
    assert_eq!(again.url, stream.url);

    let download = provider
        .download_source(&song(), original)
        .expect("a source");
    let (path, query) = parts(&download.url);
    assert_eq!(path, "/rest/download");
    assert!(!query.contains_key("format"));
    assert_eq!(download.cache_key, "srv1:t1:raw:0");
}

#[test]
fn transcodes_name_format_and_bit_rate() {
    let (_mock, provider) = connect(Setup::default());
    let source = provider
        .stream_source(&song(), quality(192, None))
        .expect("a source");
    let (_, query) = parts(&source.url);
    assert_eq!(query["format"], "mp3");
    assert_eq!(query["maxBitRate"], "192");
    assert_eq!(query["estimateContentLength"], "true");
    assert_eq!(source.cache_key, "srv1:t1:mp3:192");
    assert!(source.transcoded);
    assert_eq!(source.container.as_deref(), Some("mp3"));
    assert_eq!(source.time_offset, None);

    let (_mock, provider) = with_extensions(json!([{"name": "transcodeOffset", "versions": [1]}]));
    let source = provider
        .stream_source(&song(), quality(128, Some("opus")))
        .expect("a source");
    assert_eq!(parts(&source.url).1["format"], "opus");
    assert_eq!(source.cache_key, "srv1:t1:opus:128");
    let offset = TimeOffsetParam {
        param: "timeOffset".to_owned(),
        unit: TimeOffsetUnit::Seconds,
    };
    assert_eq!(source.time_offset, Some(offset));

    let download = provider
        .download_source(&song(), quality(128, None))
        .expect("a source");
    assert_eq!(parts(&download.url).0, "/rest/stream");
}

#[test]
fn media_addresses_use_the_credentials_of_the_mode() {
    let (_mock, provider) = connect(Setup {
        auth_mode: AuthMode::ApiKey,
        username: "",
        secret: "KEY",
        ..Setup::default()
    });
    let source = provider
        .stream_source(&song(), StreamQuality::default())
        .expect("a source");
    let (_, query) = parts(&source.url);
    assert_eq!(query["apiKey"], "KEY");
    for name in ["u", "t", "s", "p"] {
        assert!(!query.contains_key(name), "{name}");
    }
    assert_eq!(source.cache_key, "srv1:t1:raw:0");

    let (_mock, provider) = connect(Setup {
        auth_mode: AuthMode::Password,
        ..Setup::default()
    });
    let source = provider
        .stream_source(&song(), quality(96, None))
        .expect("a source");
    let (_, query) = parts(&source.url);
    assert_eq!(query["p"], "enc:7077");
    for name in ["t", "s", "apiKey"] {
        assert!(!query.contains_key(name), "{name}");
    }
    assert_eq!(source.cache_key, "srv1:t1:mp3:96");
}

#[test]
fn cover_addresses_stay_the_same() {
    let (_mock, provider) = connect(Setup::default());
    let cover = "al-1".to_owned();
    let url = provider.cover_url(&cover, Some(300));
    assert_eq!(provider.cover_url(&cover, Some(300)), url);
    let (path, query) = parts(&url);
    assert_eq!(path, "/rest/getCoverArt");
    assert_eq!(query["id"], "al-1");
    assert_eq!(query["size"], "300");
    assert!(
        !parts(&provider.cover_url(&cover, None))
            .1
            .contains_key("size")
    );
}

// --- Reporting, favorites, play queue ------------------------------------------------------------

#[test]
fn only_starts_and_plays_are_reported() {
    let (mock, provider) = connect(Setup::default());
    answer(&mock, json!({}));
    let track_id = || "t1".to_owned();
    provider
        .report_playback(&PlaybackEvent::Start {
            track_id: track_id(),
            position_ms: 0,
        })
        .expect("reported");
    let call = mock.last_call();
    assert_eq!(call.endpoint, "scrobble");
    assert_eq!(call.get("submission"), Some("false"));

    provider
        .report_playback(&PlaybackEvent::Scrobble {
            track_id: track_id(),
            played_at: 1_700_000_000_000,
        })
        .expect("reported");
    let call = mock.last_call();
    assert_eq!(call.get("time"), Some("1700000000000"));
    assert_eq!(call.get("submission"), Some("true"));

    mock.clear();
    provider
        .report_playback(&PlaybackEvent::Progress {
            track_id: track_id(),
            position_ms: 5,
            paused: false,
        })
        .expect("ignored");
    provider
        .report_playback(&PlaybackEvent::Stop {
            track_id: track_id(),
            position_ms: 5,
        })
        .expect("ignored");
    assert!(mock.calls().is_empty());
}

#[test]
fn favorites_by_kind_and_ratings() {
    let (mock, provider) = connect(Setup::default());
    answer(&mock, json!({}));
    for (kind, starred, endpoint, key) in [
        (StarrableKind::Album, true, "star", "albumId"),
        (StarrableKind::Artist, false, "unstar", "artistId"),
        (StarrableKind::Track, true, "star", "id"),
    ] {
        provider.set_starred(kind, "x1", starred).expect("starred");
        let call = mock.last_call();
        assert_eq!(call.endpoint, endpoint);
        assert_eq!(call.get(key), Some("x1"));
    }
    provider.set_rating("t1", None).expect("cleared");
    assert_eq!(mock.last_call().get("rating"), Some("0"));
    provider.set_rating("t1", Some(9)).expect("rated");
    assert_eq!(mock.last_call().get("rating"), Some("5"));

    answer(
        &mock,
        json!({"starred2": {"song": [{"id": "t1"}], "album": [{"id": "al1"}]}}),
    );
    let starred = provider.starred().expect("favorites");
    assert_eq!((starred.tracks.len(), starred.albums.len()), (1, 1));
    assert!(starred.artists.is_empty());
}

#[test]
fn the_play_queue_is_saved_and_loaded() {
    let (mock, provider) = connect(Setup::default());
    answer(&mock, json!({}));
    let queue = SavedPlayQueue {
        track_ids: ids(&["a", "b"]),
        current_id: Some("b".to_owned()),
        position_ms: 1234,
        ..SavedPlayQueue::default()
    };
    provider.save_play_queue(&queue).expect("saved");
    let call = mock.last_call();
    assert_eq!(call.all("id"), ["a", "b"]);
    assert_eq!(call.get("current"), Some("b"));
    assert_eq!(call.get("position"), Some("1234"));

    answer(
        &mock,
        json!({"playQueue": {
            "entry": [{"id": "a"}, {"id": "b"}], "current": "b", "position": 99,
            "changed": "2025-01-01T00:00:00Z", "changedBy": "web",
        }}),
    );
    let saved = provider.play_queue().expect("answered").expect("a queue");
    assert_eq!(saved.track_ids, ["a", "b"]);
    assert_eq!(saved.tracks.len(), 2);
    assert_eq!(saved.tracks[1].id, "b");
    assert_eq!(saved.current_id.as_deref(), Some("b"));
    assert_eq!(saved.position_ms, 99);
    assert_eq!(saved.changed_at.as_deref(), Some("2025-01-01T00:00:00Z"));
    assert_eq!(saved.changed_by.as_deref(), Some("web"));

    answer(&mock, json!({}));
    assert_eq!(provider.play_queue(), Ok(None));
}

// --- Errors --------------------------------------------------------------------------------------

#[test]
fn api_and_http_errors_have_their_kinds() {
    let (mock, provider) = connect(Setup::default());
    let error = || {
        provider
            .album("x")
            .map(|_| ())
            .map_err(|e| (e.kind, e.code))
    };
    mock.respond(|_| failed(70));
    assert_eq!(error(), Err((ErrorKind::NotFound, Some(70))));
    mock.respond(|_| failed(50));
    assert_eq!(error(), Err((ErrorKind::Auth, Some(50))));
    mock.respond(|_| failed(0));
    assert_eq!(error(), Err((ErrorKind::Server, Some(0))));
    mock.respond(|_| Reply::status(403));
    assert_eq!(error(), Err((ErrorKind::Auth, Some(403))));
    mock.respond(|_| Reply::status(500));
    assert_eq!(error(), Err((ErrorKind::Server, Some(500))));
    mock.respond(|_| Reply::json(json!({"nope": true})));
    assert_eq!(error(), Err((ErrorKind::InvalidResponse, None)));
    assert!(provider.ping().is_err());
}

#[test]
fn error_messages_hide_the_credentials() {
    let (mock, provider) = connect(Setup::default());
    mock.respond(|_| Reply::status(500));
    let error = provider.album("x").map(|_| ()).expect_err("fails");
    let call = mock.last_call();
    for key in ["t", "s"] {
        let secret = call.get(key).expect("sent");
        assert!(!error.message.contains(secret), "{}", error.message);
    }
}
