//! The Jellyfin adapter against a small HTTP server with canned answers, and against the local
//! dev server if one is running.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use musify_audio::api::{TimeOffsetParam, TimeOffsetUnit};
use musify_core::http::{self, Request};
use musify_core::jellyfin::JellyfinFactory;
use musify_core::model::*;
use musify_core::persist::Persist;
use musify_core::provider::{
    ErrorKind, LoginInput, MusicProvider, PlaylistChanges, ProviderFactory, ServerProbe,
};
use serde_json::{Value, json};

const SECRET: &str = "secret-token-xyz";
const VERSION: &str = env!("CARGO_PKG_VERSION");

// --- The canned server -----------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Call {
    method: String,
    path: String,
    query: String,
    params: HashMap<String, String>,
    /// Names in lower case.
    headers: HashMap<String, String>,
    body: Option<Value>,
}

impl Call {
    fn param(&self, key: &str) -> Option<&str> {
        self.params.get(key).map(String::as_str)
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

enum Reply {
    Json(Value),
    Text(&'static str),
    Status(u16),
    NoContent,
    /// Closes the connection without an answer.
    Hangup,
}

type Responder = Box<dyn Fn(&Call) -> Reply + Send>;

struct Mock {
    url: String,
    calls: Arc<Mutex<Vec<Call>>>,
    responder: Arc<Mutex<Responder>>,
}

impl Mock {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let not_found: Responder = Box::new(|_| Reply::Status(404));
        let responder = Arc::new(Mutex::new(not_found));
        let (seen, answers) = (calls.clone(), responder.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &seen, &answers);
            }
        });
        Self {
            url,
            calls,
            responder,
        }
    }

    fn respond(&self, answer: impl Fn(&Call) -> Reply + Send + 'static) {
        *self.responder.lock().unwrap() = Box::new(answer);
    }

    fn json(&self, value: Value) {
        self.respond(move |_| Reply::Json(value.clone()));
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    fn last(&self) -> Call {
        self.calls().pop().expect("a request")
    }

    fn clear(&self) {
        self.calls.lock().unwrap().clear();
    }
}

/// One request per connection, so that a single thread is enough for parallel requests.
fn serve(mut stream: TcpStream, calls: &Mutex<Vec<Call>>, responder: &Mutex<Responder>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Some(call) = read_call(&stream) else {
        return;
    };
    let reply = (responder.lock().unwrap())(&call);
    calls.lock().unwrap().push(call);
    let (status, body) = match reply {
        Reply::Json(value) => (200, value.to_string()),
        Reply::Text(text) => (200, text.to_owned()),
        Reply::Status(status) => (status, "error".to_owned()),
        Reply::NoContent => (204, String::new()),
        Reply::Hangup => return,
    };
    let length = body.len();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} Canned\r\nContent-Type: application/json\r\n\
         Content-Length: {length}\r\nConnection: close\r\n\r\n{body}"
    );
    let _ = stream.flush();
}

fn read_call(stream: &TcpStream) -> Option<Call> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let mut headers = HashMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let Some((name, value)) = header.split_once(':') else {
            break;
        };
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let length = headers.get("content-length");
    let length = length.and_then(|l| l.parse().ok()).unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    Some(Call {
        method,
        path: path.to_owned(),
        query: query.to_owned(),
        params: url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect(),
        headers,
        body: serde_json::from_slice(&body).ok(),
    })
}

// --- Helpers ---------------------------------------------------------------------------------------

struct Setup {
    // Dropped before the folder it writes to.
    factory: JellyfinFactory,
    dir: tempfile::TempDir,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let factory = JellyfinFactory {
        persist: Persist::new(dir.path().into()),
    };
    Setup { factory, dir }
}

fn server_config(url: &str) -> ServerConfig {
    ServerConfig {
        id: "srv1".into(),
        kind: ServerKind::Jellyfin,
        name: "Test".into(),
        url: url.into(),
        username: "bob".into(),
        user_id: Some("user1".into()),
        server_type: Some("jellyfin".into()),
        server_version: Some("12.2.0".into()),
        allow_insecure_tls: None,
        auth_mode: None,
        added_at: "2025-01-01T00:00:00Z".into(),
    }
}

/// A connected provider, with the requests of connecting forgotten.
fn connected() -> (Mock, Arc<dyn MusicProvider>) {
    let mock = Mock::start();
    mock.json(json!({ "Id": "user1" }));
    let setup = setup();
    let server = server_config(&mock.url);
    let provider = setup.factory.connect(&server, SECRET).unwrap();
    setup.factory.persist.flush();
    mock.clear();
    (mock, provider)
}

fn rich() -> Value {
    serde_json::from_str(include_str!("fixtures/jellyfin/rich_track.json")).unwrap()
}

fn rich_as(id: &str) -> Value {
    let mut item = rich();
    item["Id"] = json!(id);
    item
}

fn entry(id: &str, entry_id: &str) -> Value {
    let mut item = rich_as(id);
    item["PlaylistItemId"] = json!(entry_id);
    item
}

fn items(list: Vec<Value>) -> Value {
    json!({ "TotalRecordCount": list.len(), "Items": list })
}

/// What the player hands to lyrics and media calls.
fn song() -> Track {
    Track {
        id: "t1".into(),
        server_id: "srv1".into(),
        format: AudioFormat {
            container: Some("flac".into()),
            ..AudioFormat::default()
        },
        ..Track::default()
    }
}

fn in_playlist(entry_ids: &[&str]) -> Vec<Arc<Track>> {
    let track = |entry: &&str| {
        Arc::new(Track {
            playlist_entry_id: Some((*entry).to_owned()),
            ..song()
        })
    };
    entry_ids.iter().map(track).collect()
}

fn ids<'a>(ids: impl IntoIterator<Item = &'a String>) -> Vec<&'a str> {
    ids.into_iter().map(String::as_str).collect()
}

#[track_caller]
fn assert_params(params: &HashMap<String, String>, expected: &[(&str, &str)]) {
    for (key, value) in expected {
        assert_eq!(params.get(*key).map(String::as_str), Some(*value), "{key}");
    }
}

fn found(url: &str) -> ServerProbe {
    ServerProbe {
        kind: ServerKind::Jellyfin,
        server_type: Some("jellyfin".into()),
        server_version: Some("12.2.0".into()),
        url: url.into(),
    }
}

fn input(url: &str, username: &str, password: &str, name: Option<&str>) -> LoginInput {
    LoginInput {
        url: url.into(),
        username: username.into(),
        password: password.into(),
        name: name.map(str::to_owned),
    }
}

fn header_without_token(header: &str) -> String {
    let id = header
        .split("DeviceId=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("a device id");
    assert_eq!(id.len(), 32, "{id}");
    assert!(id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    format!(
        "MediaBrowser Client=\"Musify\", Device=\"Musify Desktop\", DeviceId=\"{id}\", \
         Version=\"{VERSION}\""
    )
}

// --- Probe, login and connect ----------------------------------------------------------------------

#[test]
fn the_device_id_is_random_kept_and_stable() {
    let mock = Mock::start();
    mock.json(json!({ "Id": "user1" }));
    let server = server_config(&mock.url);
    let setup = setup();
    setup.factory.connect(&server, SECRET).unwrap();
    let stored: String = setup
        .factory
        .persist
        .read("device.json", "deviceId")
        .unwrap();
    setup.factory.persist.flush();

    // As after a restart.
    let again = JellyfinFactory {
        persist: Persist::new(setup.dir.path().into()),
    };
    again.connect(&server, SECRET).unwrap();
    for call in mock.calls() {
        let header = call.header("authorization").unwrap();
        assert!(header.starts_with(&header_without_token(header)));
        assert!(
            header.contains(&format!("DeviceId=\"{stored}\"")),
            "{header}"
        );
    }
}

#[test]
fn probe_recognizes_jellyfin_without_sending_credentials() {
    let mock = Mock::start();
    let info = include_str!("fixtures/jellyfin/public_info.json");
    mock.respond(move |_| Reply::Text(info));
    let setup = setup();
    let result = setup.factory.probe(&format!("{}/", mock.url));
    assert_eq!(result, Ok(Some(found(&mock.url))));
    assert_eq!(mock.last().path, "/System/Info/Public");
    assert_eq!(mock.last().header("authorization"), None);

    mock.json(json!({ "Id": "x", "Version": "10.8.0" }));
    let probe = setup.factory.probe(&mock.url).unwrap().unwrap();
    assert_eq!(probe.server_version.as_deref(), Some("10.8.0"));
}

#[test]
fn probe_returns_nothing_for_other_servers() {
    let mock = Mock::start();
    let setup = setup();
    let answers: [fn() -> Reply; 5] = [
        || Reply::Status(404),
        || Reply::Text("<html></html>"),
        || Reply::Json(json!({ "hello": "world" })),
        || Reply::Json(json!({ "ProductName": "Something Else" })),
        || Reply::Json(Value::Null),
    ];
    for answer in answers {
        mock.respond(move |_| answer());
        assert_eq!(setup.factory.probe(&mock.url), Ok(None));
    }
}

#[test]
fn probe_passes_network_errors_on() {
    let mock = Mock::start();
    mock.respond(|_| Reply::Hangup);
    let error = setup().factory.probe(&mock.url).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Network);
}

#[test]
fn login_returns_the_token_as_secret_and_stores_the_user_id() {
    let mock = Mock::start();
    mock.json(json!({ "AccessToken": "tok-123", "User": { "Id": "user-9", "Name": "Bob" } }));
    let entered = input(&mock.url, " bob ", "pw", None);
    let result = setup().factory.login(&entered, &found(&mock.url)).unwrap();

    assert_eq!(result.secret, "tok-123");
    let server = result.server;
    let host = mock.url.trim_start_matches("http://");
    assert_eq!(server.kind, ServerKind::Jellyfin);
    assert_eq!(server.name, format!("Jellyfin ({host})"));
    assert_eq!(server.url, mock.url);
    assert_eq!(server.username, "bob");
    assert_eq!(server.user_id.as_deref(), Some("user-9"));
    assert_eq!(server.server_type.as_deref(), Some("jellyfin"));
    assert_eq!(server.server_version.as_deref(), Some("12.2.0"));
    assert_eq!(server.id.len(), 36);
    assert!(server.added_at.ends_with('Z'), "{}", server.added_at);

    let call = mock.last();
    assert_eq!((call.method.as_str(), call.query.as_str()), ("POST", ""));
    assert_eq!(call.path, "/Users/AuthenticateByName");
    assert_eq!(call.body, Some(json!({ "Username": "bob", "Pw": "pw" })));
    assert_eq!(call.header("content-type"), Some("application/json"));
    let header = call.header("authorization").unwrap();
    assert_eq!(header, header_without_token(header));
}

#[test]
fn login_takes_a_name_and_reports_failures() {
    let mock = Mock::start();
    let setup = setup();
    let entered = input(&mock.url, "bob", "pw", Some("Mine"));
    let probe = found(&mock.url);
    mock.json(json!({ "AccessToken": "t", "User": { "Id": "u" } }));
    let result = setup.factory.login(&entered, &probe).unwrap();
    assert_eq!(result.server.name, "Mine");

    mock.respond(|_| Reply::Status(401));
    let error = setup.factory.login(&entered, &probe).err().unwrap();
    assert_eq!((error.kind, error.code), (ErrorKind::Auth, Some(401)));

    mock.json(json!({ "User": { "Id": "u" } }));
    let error = setup.factory.login(&entered, &probe).err().unwrap();
    assert_eq!(error.kind, ErrorKind::InvalidResponse);
}

#[test]
fn connect_checks_the_token_and_knows_what_jellyfin_can_do() {
    let mock = Mock::start();
    mock.json(json!({ "Id": "user1" }));
    let setup = setup();
    let server = server_config(&mock.url);
    let provider = setup.factory.connect(&server, "secret-token").unwrap();
    assert_eq!(
        *provider.capabilities(),
        Capabilities {
            lyrics: true,
            synced_lyrics: true,
            word_synced_lyrics: true,
            similar_tracks: true,
            artist_info: true,
            top_tracks: true,
            play_queue_sync: false,
            transcode_offset: true,
            playlist_reorder: PlaylistReorder::Move,
            public_playlists: true,
            ratings: false,
            transcoding: true,
        }
    );
    assert_eq!(mock.calls().len(), 1);
    let call = mock.last();
    assert_eq!((call.path.as_str(), call.query.as_str()), ("/Users/Me", ""));
    let header = call.header("authorization").unwrap();
    assert!(header.ends_with(", Token=\"secret-token\""), "{header}");

    let without_user = ServerConfig {
        user_id: None,
        ..server.clone()
    };
    mock.json(json!({ "Id": "resolved" }));
    let provider = setup.factory.connect(&without_user, "t").unwrap();
    assert_eq!(provider.server().user_id.as_deref(), Some("resolved"));

    mock.respond(|_| Reply::Status(401));
    let error = setup.factory.connect(&server, "stale").err().unwrap();
    assert_eq!(error.kind, ErrorKind::Auth);
}

// --- Browsing --------------------------------------------------------------------------------------

#[test]
fn the_token_travels_in_the_header_only() {
    let (mock, provider) = connected();
    mock.json(items(vec![]));
    let options = AlbumListOptions::default();
    provider
        .album_list(AlbumListType::Random, &options)
        .unwrap();
    let call = mock.last();
    let header = call.header("authorization").unwrap();
    assert!(header.contains(&format!("Token=\"{SECRET}\"")));
    assert!(!call.query.contains(SECRET) && !call.path.contains(SECRET));
    assert!(!call.query.to_lowercase().contains("api_key"));
}

#[test]
fn albums_load_with_their_tracks_in_disc_order() {
    let (mock, provider) = connected();
    mock.respond(|call| {
        Reply::Json(if call.path == "/Items/al1" {
            json!({ "Id": "al1", "Name": "Alb", "AlbumArtist": "A", "Type": "MusicAlbum" })
        } else {
            items(vec![rich()])
        })
    });
    let album = provider.album("al1").unwrap();
    let calls = mock.calls();
    let query = calls.iter().find(|c| c.path == "/Items").unwrap();
    assert_params(
        &query.params,
        &[
            ("parentId", "al1"),
            ("includeItemTypes", "Audio"),
            ("sortBy", "ParentIndexNumber,IndexNumber,SortName"),
            ("userId", "user1"),
        ],
    );
    assert!(query.param("fields").unwrap().contains("MediaSources"));
    assert_eq!(album.album.id, "al1");
    assert_eq!(
        (album.album.track_count, album.album.duration_ms),
        (1, 200_500)
    );
    assert_eq!(album.tracks[0].id, "t1");
    assert_eq!(album.tracks[0].server_id, "srv1");

    mock.clear();
    mock.json(rich());
    assert_eq!(provider.track("t1").unwrap().title, "Song");
    assert_eq!(mock.last().path, "/Items/t1");
    assert_eq!(mock.last().param("userId"), Some("user1"));
}

#[test]
fn artists_are_paged_through_large_libraries() {
    let (mock, provider) = connected();
    mock.respond(|call| {
        let (count, start) = match call.param("startIndex") {
            Some("0") => (1000, 0),
            _ => (200, 1000),
        };
        let page: Vec<Value> = (start..start + count)
            .map(|i| json!({ "Id": format!("a{i}"), "Name": format!("A{i}"), "AlbumCount": 1 }))
            .collect();
        Reply::Json(json!({ "Items": page, "TotalRecordCount": 1200 }))
    });
    let artists = provider.artists().unwrap();
    assert_eq!(artists.len(), 1200);
    assert_eq!(
        (artists[0].id.as_str(), artists[0].album_count),
        ("a0", Some(1))
    );
    let calls = mock.calls();
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|c| c.path == "/Artists/AlbumArtists"));
    assert_eq!(calls[0].param("fields"), Some("ItemCounts"));
}

#[test]
fn an_artist_comes_with_albums_newest_first() {
    let (mock, provider) = connected();
    mock.respond(|call| {
        Reply::Json(if call.path == "/Items/ar1" {
            json!({ "Id": "ar1", "Name": "A", "ImageTags": { "Primary": "tg" },
                    "UserData": { "IsFavorite": true } })
        } else {
            items(vec![
                json!({ "Id": "old", "Name": "Old", "ProductionYear": 2001 }),
                json!({ "Id": "none", "Name": "No year" }),
                json!({ "Id": "new", "Name": "New", "ProductionYear": 2020 }),
            ])
        })
    });
    let detail = provider.artist("ar1").unwrap();
    let calls = mock.calls();
    let query = calls.iter().find(|c| c.path == "/Items").unwrap();
    assert_eq!(query.param("albumArtistIds"), Some("ar1"));
    assert_eq!(query.param("includeItemTypes"), Some("MusicAlbum"));
    assert_eq!(detail.artist.cover.as_deref(), Some("ar1:tg"));
    assert_eq!(
        (detail.artist.starred, detail.artist.album_count),
        (true, Some(3))
    );
    assert_eq!(
        ids(detail.albums.iter().map(|a| &a.id)),
        ["new", "old", "none"]
    );
}

#[test]
fn artist_info_is_built_from_overview_image_and_similar_artists() {
    let (mock, provider) = connected();
    mock.respond(|call| {
        Reply::Json(if call.path == "/Artists/ar1/Similar" {
            items(vec![json!({ "Id": "ar2", "Name": "Similar" })])
        } else {
            json!({ "Id": "ar1", "Name": "A", "Overview": "Bio text",
                    "ImageTags": { "Primary": "tg" },
                    "ExternalUrls": [{ "Name": "MB", "Url": "https://musicbrainz.org/artist/x" }] })
        })
    });
    let info = provider.artist_info("ar1").unwrap().unwrap();
    assert_eq!(info.biography.as_deref(), Some("Bio text"));
    assert_eq!(
        info.external_url.as_deref(),
        Some("https://musicbrainz.org/artist/x")
    );
    assert_eq!(info.similar_artists[0].name, "Similar");
    let image = info.image_url.unwrap();
    assert_eq!(
        image,
        format!(
            "{}/Items/ar1/Images/Primary?maxWidth=1200&quality=90&tag=tg",
            mock.url
        )
    );
    let calls = mock.calls();
    let similar = calls.iter().find(|c| c.path == "/Artists/ar1/Similar");
    assert_eq!(similar.unwrap().param("userId"), Some("user1"));

    // Nothing to show, and a server without the similar endpoint.
    mock.respond(|call| match call.path.as_str() {
        "/Items/ar1" => Reply::Json(json!({ "Id": "ar1", "Name": "A", "Overview": "  " })),
        _ => Reply::Status(404),
    });
    assert_eq!(provider.artist_info("ar1"), Ok(None));
}

#[test]
fn top_tracks_are_sorted_by_plays() {
    let (mock, provider) = connected();
    mock.json(items(vec![rich()]));
    let known = ArtistRef {
        id: Some("ar1".into()),
        name: "A".into(),
    };
    assert_eq!(provider.top_tracks(&known, 5).unwrap().len(), 1);
    assert_params(
        &mock.last().params,
        &[
            ("artistIds", "ar1"),
            ("sortBy", "PlayCount,SortName"),
            ("sortOrder", "Descending"),
            ("limit", "5"),
        ],
    );

    // Without an id the artist is looked up by name.
    mock.respond(|call| {
        Reply::Json(if call.path == "/Artists" {
            items(vec![
                json!({ "Id": "x", "Name": "Other" }),
                json!({ "Id": "ar9", "Name": "a" }),
            ])
        } else {
            items(vec![rich()])
        })
    });
    let named = |name: &str| ArtistRef {
        id: None,
        name: name.into(),
    };
    provider.top_tracks(&named("A"), 20).unwrap();
    assert_eq!(mock.last().param("artistIds"), Some("ar9"));
    mock.json(items(vec![]));
    assert!(
        provider
            .top_tracks(&named("Nobody"), 20)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn similar_tracks_leave_out_the_seed() {
    let (mock, provider) = connected();
    mock.json(items(vec![rich_as("t1"), rich_as("t2"), rich_as("t3")]));
    let tracks = provider.similar_tracks("t1", 2).unwrap();
    assert_eq!(mock.last().path, "/Items/t1/InstantMix");
    assert_eq!(mock.last().param("limit"), Some("3"));
    assert_eq!(ids(tracks.iter().map(|t| &t.id)), ["t2", "t3"]);
}

#[test]
fn random_genre_tracks_and_genres() {
    let (mock, provider) = connected();
    mock.json(items(vec![rich()]));
    let options = RandomOptions {
        size: Some(7),
        genre: Some("Rock, Pop".into()),
        from_year: Some(1999),
        to_year: Some(2001),
    };
    provider.random_tracks(&options).unwrap();
    assert_params(
        &mock.last().params,
        &[
            ("includeItemTypes", "Audio"),
            ("sortBy", "Random"),
            ("limit", "7"),
            ("genres", "Rock, Pop"),
            ("years", "1999,2000,2001"),
        ],
    );
    let page = PageOptions {
        size: Some(10),
        offset: Some(20),
    };
    provider.tracks_by_genre("Jazz", page).unwrap();
    assert_params(
        &mock.last().params,
        &[("genres", "Jazz"), ("limit", "10"), ("startIndex", "20")],
    );

    mock.json(items(vec![
        json!({ "Id": "g", "Name": "Jazz", "SongCount": 12, "AlbumCount": 2 }),
        json!({ "Id": "h", "Name": "Pop" }),
        json!({ "Id": "i" }),
    ]));
    let genre = |name: &str, tracks, albums| Genre {
        name: name.into(),
        track_count: tracks,
        album_count: albums,
    };
    assert_eq!(
        provider.genres().unwrap(),
        vec![genre("Jazz", Some(12), Some(2)), genre("Pop", None, None)]
    );
    assert_eq!(mock.last().path, "/MusicGenres");
}

#[test]
fn search_skips_kinds_with_a_limit_of_zero() {
    let (mock, provider) = connected();
    mock.respond(|call| {
        Reply::Json(if call.path == "/Artists" {
            items(vec![json!({ "Id": "ar1", "Name": "A" })])
        } else if call.param("includeItemTypes") == Some("MusicAlbum") {
            items(vec![json!({ "Id": "al1", "Name": "Alb" })])
        } else {
            items(vec![rich()])
        })
    });
    let limits = SearchLimits {
        artists: Some(3),
        albums: Some(4),
        tracks: Some(5),
        offset: Some(10),
    };
    let result = provider.search("son", limits).unwrap();
    assert_eq!(result.artists[0].id, "ar1");
    assert_eq!(result.albums[0].id, "al1");
    assert_eq!(result.tracks[0].id, "t1");
    assert_eq!(mock.calls().len(), 3);
    for call in mock.calls() {
        assert_params(&call.params, &[("searchTerm", "son"), ("startIndex", "10")]);
    }

    mock.clear();
    let only_tracks = SearchLimits {
        artists: Some(0),
        albums: Some(0),
        ..SearchLimits::default()
    };
    assert!(
        provider
            .search("x", only_tracks)
            .unwrap()
            .artists
            .is_empty()
    );
    assert_eq!(mock.calls().len(), 1);
}

// --- Album lists -----------------------------------------------------------------------------------

#[test]
fn album_list_types_map_to_their_queries() {
    let (mock, provider) = connected();
    mock.json(items(vec![]));
    let cases: [(AlbumListType, &[(&str, &str)]); 6] = [
        (
            AlbumListType::RecentlyAdded,
            &[
                ("sortBy", "DateCreated,SortName"),
                ("sortOrder", "Descending"),
            ],
        ),
        (AlbumListType::Random, &[("sortBy", "Random")]),
        (
            AlbumListType::AlphabeticalByName,
            &[("sortBy", "SortName"), ("sortOrder", "Ascending")],
        ),
        (
            AlbumListType::AlphabeticalByArtist,
            &[
                ("sortBy", "AlbumArtist,SortName"),
                ("sortOrder", "Ascending"),
            ],
        ),
        (
            AlbumListType::HighestRated,
            &[
                ("sortBy", "CommunityRating,SortName"),
                ("sortOrder", "Descending"),
            ],
        ),
        (AlbumListType::Starred, &[("isFavorite", "true")]),
    ];
    for (kind, expected) in cases {
        provider
            .album_list(kind, &AlbumListOptions::default())
            .unwrap();
        let call = mock.last();
        assert_eq!(call.path, "/Items");
        assert_params(
            &call.params,
            &[
                ("includeItemTypes", "MusicAlbum"),
                ("recursive", "true"),
                ("userId", "user1"),
                ("limit", "50"),
                ("startIndex", "0"),
            ],
        );
        assert_params(&call.params, expected);
    }
}

#[test]
fn album_lists_filter_by_genre_and_years() {
    let (mock, provider) = connected();
    mock.json(items(vec![]));
    let by_genre = AlbumListOptions {
        genre: Some("Hip-Hop".into()),
        size: Some(9999),
        offset: Some(10),
        ..AlbumListOptions::default()
    };
    provider
        .album_list(AlbumListType::ByGenre, &by_genre)
        .unwrap();
    assert_params(
        &mock.last().params,
        &[
            ("genres", "Hip-Hop"),
            ("limit", "500"),
            ("startIndex", "10"),
        ],
    );

    let years = |from, to| AlbumListOptions {
        from_year: Some(from),
        to_year: Some(to),
        ..AlbumListOptions::default()
    };
    let up = years(1990, 1993);
    provider.album_list(AlbumListType::ByYear, &up).unwrap();
    assert_params(
        &mock.last().params,
        &[
            ("years", "1990,1991,1992,1993"),
            ("sortBy", "ProductionYear,SortName"),
            ("sortOrder", "Ascending"),
        ],
    );
    let down = years(1993, 1990);
    provider.album_list(AlbumListType::ByYear, &down).unwrap();
    assert_params(
        &mock.last().params,
        &[
            ("years", "1990,1991,1992,1993"),
            ("sortOrder", "Descending"),
        ],
    );
}

#[test]
fn recently_played_albums_are_derived_from_played_tracks() {
    let (mock, provider) = connected();
    mock.respond(|call| {
        Reply::Json(if call.param("includeItemTypes") == Some("Audio") {
            items(vec![
                json!({ "Id": "t1", "AlbumId": "alB" }),
                json!({ "Id": "t2", "AlbumId": "alA" }),
                json!({ "Id": "t3", "AlbumId": "alB" }),
                json!({ "Id": "t4" }),
            ])
        } else {
            // The server answers in its own order.
            items(vec![
                json!({ "Id": "alA", "Name": "A" }),
                json!({ "Id": "alB", "Name": "B" }),
            ])
        })
    });
    let options = AlbumListOptions {
        size: Some(10),
        ..AlbumListOptions::default()
    };
    let albums = provider
        .album_list(AlbumListType::RecentlyPlayed, &options)
        .unwrap();
    assert_eq!(ids(albums.iter().map(|a| &a.id)), ["alB", "alA"]);
    let calls = mock.calls();
    assert_params(
        &calls[0].params,
        &[
            ("filters", "IsPlayed"),
            ("sortBy", "DatePlayed"),
            ("sortOrder", "Descending"),
            ("limit", "500"),
        ],
    );
    assert_eq!(calls[1].param("ids"), Some("alB,alA"));
}

#[test]
fn most_played_albums_sum_their_plays_and_are_paged() {
    let (mock, provider) = connected();
    mock.respond(|call| {
        let played = |id: &str, album: &str, count: u32| {
            json!({ "Id": id, "AlbumId": album, "UserData": { "PlayCount": count } })
        };
        Reply::Json(if call.param("includeItemTypes") == Some("Audio") {
            items(vec![
                played("t1", "alA", 9),
                played("t2", "alB", 5),
                played("t3", "alB", 5),
                played("t4", "alC", 1),
            ])
        } else {
            items(vec![
                json!({ "Id": "alC", "Name": "C" }),
                json!({ "Id": "alA", "Name": "A" }),
            ])
        })
    });
    let options = AlbumListOptions {
        size: Some(2),
        offset: Some(1),
        ..AlbumListOptions::default()
    };
    let albums = provider
        .album_list(AlbumListType::MostPlayed, &options)
        .unwrap();
    let calls = mock.calls();
    assert_eq!(calls[0].param("sortBy"), Some("PlayCount"));
    // alB (10) beats alA (9) beats alC (1); the offset skips the first.
    assert_eq!(calls[1].param("ids"), Some("alA,alC"));
    assert_eq!(ids(albums.iter().map(|a| &a.id)), ["alA", "alC"]);

    // Nothing played: no second request.
    mock.clear();
    mock.json(items(vec![]));
    let none = provider.album_list(AlbumListType::RecentlyPlayed, &options);
    assert_eq!(none, Ok(vec![]));
    assert_eq!(mock.calls().len(), 1);
}

// --- Favorites -------------------------------------------------------------------------------------

#[test]
fn favorites_are_listed_set_and_cleared() {
    let (mock, provider) = connected();
    mock.respond(|call| {
        let favorite = json!({ "IsFavorite": true });
        Reply::Json(if call.path == "/Artists" {
            items(vec![
                json!({ "Id": "ar1", "Name": "A", "UserData": favorite }),
            ])
        } else if call.param("includeItemTypes") == Some("MusicAlbum") {
            items(vec![
                json!({ "Id": "al1", "Name": "Alb", "UserData": favorite }),
            ])
        } else {
            items(vec![rich()])
        })
    });
    let starred = provider.starred().unwrap();
    assert_eq!(starred.tracks.len(), 1);
    assert!(starred.albums[0].starred && starred.artists[0].starred);
    for call in mock.calls() {
        assert_eq!(call.param("isFavorite"), Some("true"));
    }

    mock.json(json!({ "IsFavorite": true }));
    provider
        .set_starred(StarrableKind::Track, "t1", true)
        .unwrap();
    let call = mock.last();
    assert_eq!(call.method, "POST");
    assert_eq!(call.path, "/UserFavoriteItems/t1");
    assert_eq!(call.param("userId"), Some("user1"));
    provider
        .set_starred(StarrableKind::Album, "al1", false)
        .unwrap();
    assert_eq!(mock.last().method, "DELETE");
    assert_eq!(mock.last().path, "/UserFavoriteItems/al1");
}

// --- Playlists -------------------------------------------------------------------------------------

#[test]
fn playlists_are_listed() {
    let (mock, provider) = connected();
    mock.json(items(vec![json!({
        "Id": "p1", "Name": "Mix", "ChildCount": 3, "RunTimeTicks": 30_000_000,
        "DateCreated": "2025-02-02T00:00:00Z"
    })]));
    let list = provider.playlists().unwrap();
    assert_eq!(mock.last().param("includeItemTypes"), Some("Playlist"));
    assert_eq!(
        list,
        vec![Playlist {
            id: "p1".into(),
            server_id: "srv1".into(),
            name: "Mix".into(),
            track_count: 3,
            duration_ms: 3000,
            created_at: Some("2025-02-02T00:00:00Z".into()),
            ..Playlist::default()
        }]
    );
}

#[test]
fn a_playlist_has_entry_ids_visibility_and_edit_rights() {
    let (mock, provider) = connected();
    let answer = |can_edit: bool| {
        move |call: &Call| {
            Reply::Json(match call.path.as_str() {
                "/Playlists/p1/Items" => items(vec![entry("t1", "e-t1"), entry("t1", "e-dup")]),
                "/Playlists/p1" => json!({
                    "OpenAccess": true,
                    "Shares": [{ "UserId": "user1", "CanEdit": can_edit }]
                }),
                _ => json!({ "Id": "p1", "Name": "Mix", "CanDelete": true }),
            })
        }
    };
    mock.respond(answer(false));
    let detail = provider.playlist("p1").unwrap();
    let playlist = &detail.playlist;
    assert_eq!(
        (playlist.id.as_str(), playlist.name.as_str()),
        ("p1", "Mix")
    );
    assert_eq!(
        (playlist.public, playlist.read_only, playlist.track_count),
        (true, true, 2)
    );
    assert_eq!(playlist.duration_ms, 401_000);
    let entries: Vec<_> = detail
        .tracks
        .iter()
        .map(|t| t.playlist_entry_id.as_deref().unwrap())
        .collect();
    assert_eq!(entries, ["e-t1", "e-dup"]);

    mock.respond(answer(true));
    assert!(!provider.playlist("p1").unwrap().playlist.read_only);

    // Sharing info that may not be seen means someone else's playlist.
    mock.respond(|call| match call.path.as_str() {
        "/Playlists/p1/Items" => Reply::Json(items(vec![entry("t1", "e-t1")])),
        "/Playlists/p1" => Reply::Status(403),
        _ => Reply::Json(json!({ "Id": "p1", "Name": "Mix" })),
    });
    let playlist = provider.playlist("p1").unwrap().playlist;
    assert_eq!((playlist.read_only, playlist.public), (true, false));
}

#[test]
fn a_playlist_is_created_with_its_tracks() {
    let (mock, provider) = connected();
    mock.respond(|call| {
        Reply::Json(if call.method == "POST" {
            json!({ "Id": "new1" })
        } else {
            json!({ "Id": "new1", "Name": "Fresh", "ChildCount": 2 })
        })
    });
    let tracks = ["t1".to_owned(), "t2".to_owned()];
    let playlist = provider.create_playlist("Fresh", &tracks).unwrap();
    assert_eq!(
        mock.calls()[0].body,
        Some(json!({
            "Name": "Fresh", "Ids": ["t1", "t2"], "UserId": "user1",
            "MediaType": "Audio", "IsPublic": false
        }))
    );
    assert_eq!(
        (playlist.id.as_str(), playlist.name.as_str()),
        ("new1", "Fresh")
    );
    assert_eq!((playlist.track_count, playlist.public), (2, false));
}

#[test]
fn a_playlist_is_renamed_but_has_no_description() {
    let (mock, provider) = connected();
    mock.respond(|_| Reply::NoContent);
    let changes = PlaylistChanges {
        name: Some("New".into()),
        public: Some(true),
        ..PlaylistChanges::default()
    };
    provider.update_playlist("p1", &changes).unwrap();
    let call = mock.last();
    assert_eq!(
        (call.method.as_str(), call.path.as_str()),
        ("POST", "/Playlists/p1")
    );
    assert_eq!(call.body, Some(json!({ "Name": "New", "IsPublic": true })));
    let changes = PlaylistChanges {
        public: Some(false),
        ..PlaylistChanges::default()
    };
    provider.update_playlist("p1", &changes).unwrap();
    assert_eq!(mock.last().body, Some(json!({ "IsPublic": false })));

    mock.clear();
    let comment = PlaylistChanges {
        comment: Some("x".into()),
        ..PlaylistChanges::default()
    };
    let error = provider.update_playlist("p1", &comment).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert!(mock.calls().is_empty());
}

#[test]
fn tracks_are_added_in_chunks_and_removed_by_position() {
    let (mock, provider) = connected();
    mock.respond(|_| Reply::NoContent);
    let tracks: Vec<String> = (0..250).map(|i| format!("t{i}")).collect();
    provider.add_to_playlist("p1", &tracks).unwrap();
    let calls = mock.calls();
    assert_eq!(calls.len(), 3);
    assert!(
        calls
            .iter()
            .all(|c| c.method == "POST" && c.path == "/Playlists/p1/Items")
    );
    let sent: Vec<&str> = calls
        .iter()
        .flat_map(|c| c.param("ids").unwrap().split(','))
        .collect();
    assert_eq!(sent, ids(&tracks));
    assert_eq!(calls[0].param("userId"), Some("user1"));
    mock.clear();
    provider.add_to_playlist("p1", &[]).unwrap();
    assert!(mock.calls().is_empty());

    mock.respond(|call| match call.method.as_str() {
        "GET" => Reply::Json(items(vec![
            entry("a", "e-a"),
            entry("b", "e-b"),
            entry("c", "e-c"),
        ])),
        _ => Reply::NoContent,
    });
    provider.remove_from_playlist("p1", &[2, 0, 9]).unwrap();
    let calls = mock.calls();
    assert_eq!(
        (calls[0].method.as_str(), calls[0].path.as_str()),
        ("GET", "/Playlists/p1/Items")
    );
    assert_eq!(calls[1].method, "DELETE");
    assert_eq!(calls[1].path, "/Playlists/p1/Items");
    assert_eq!(calls[1].param("entryIds"), Some("e-c,e-a"));

    mock.respond(|_| Reply::NoContent);
    provider.delete_playlist("p1").unwrap();
    assert_eq!(mock.last().method, "DELETE");
    assert_eq!(mock.last().path, "/Items/p1");
}

/// A playlist of the entries e-a to e-d that accepts every change, or no move at all.
fn reorderable(move_status: Option<u16>) -> (Mock, Arc<dyn MusicProvider>) {
    let (mock, provider) = connected();
    mock.respond(move |call| match (call.method.as_str(), move_status) {
        ("GET", _) => Reply::Json(items(
            ["a", "b", "c", "d"]
                .iter()
                .map(|id| entry(id, &format!("e-{id}")))
                .collect(),
        )),
        (_, Some(status)) if call.path.contains("/Move/") => Reply::Status(status),
        _ => Reply::NoContent,
    });
    (mock, provider)
}

fn moves(mock: &Mock) -> Vec<String> {
    let calls = mock.calls().into_iter();
    calls
        .filter(|c| c.path.contains("/Move/"))
        .map(|c| format!("{} {}", c.method, c.path))
        .collect()
}

#[test]
fn reordering_moves_only_what_is_needed() {
    let (mock, provider) = reorderable(None);
    // a,b,c,d -> b,c,d,a: one move.
    let order = in_playlist(&["e-b", "e-c", "e-d", "e-a"]);
    provider.reorder_playlist("p1", &order).unwrap();
    assert_eq!(moves(&mock), ["POST /Playlists/p1/Items/e-a/Move/3"]);
    assert!(mock.calls().iter().all(|c| c.method != "DELETE"));

    mock.clear();
    let reversed = in_playlist(&["e-d", "e-c", "e-b", "e-a"]);
    provider.reorder_playlist("p1", &reversed).unwrap();
    assert_eq!(
        moves(&mock),
        [
            "POST /Playlists/p1/Items/e-d/Move/0",
            "POST /Playlists/p1/Items/e-c/Move/1",
            "POST /Playlists/p1/Items/e-b/Move/2",
        ]
    );

    mock.clear();
    let unchanged = in_playlist(&["e-a", "e-b", "e-c", "e-d"]);
    provider.reorder_playlist("p1", &unchanged).unwrap();
    assert_eq!(mock.calls().len(), 1);
    assert_eq!(mock.last().method, "GET");
}

#[test]
fn a_failed_move_is_reported_and_nothing_is_removed() {
    let (mock, provider) = reorderable(Some(500));
    let order = in_playlist(&["e-b", "e-a", "e-c", "e-d"]);
    let error = provider.reorder_playlist("p1", &order).unwrap_err();
    assert_eq!((error.kind, error.code), (ErrorKind::Server, Some(500)));
    let methods: Vec<String> = mock.calls().into_iter().map(|c| c.method).collect();
    assert_eq!(methods, ["GET", "POST"]);
    assert!(mock.last().path.contains("/Move/"));
}

#[test]
fn reordering_writes_nothing_when_the_entries_do_not_match() {
    let (mock, provider) = reorderable(None);
    let without_entries: Vec<Arc<Track>> = (0..4).map(|_| Arc::new(song())).collect();
    assert!(provider.reorder_playlist("p1", &without_entries).is_err());
    // The server holds two entries the caller does not know about.
    let partial = in_playlist(&["e-b", "e-a"]);
    assert!(provider.reorder_playlist("p1", &partial).is_err());
    let doubled = in_playlist(&["e-a", "e-a", "e-c", "e-d"]);
    assert!(provider.reorder_playlist("p1", &doubled).is_err());
    assert!(mock.calls().iter().all(|c| c.method == "GET"));
}

// --- Lyrics, media and reports ---------------------------------------------------------------------

#[test]
fn synced_lyrics_come_with_word_timing() {
    let (mock, provider) = connected();
    let answer = include_str!("fixtures/jellyfin/lyrics_synced.json");
    mock.respond(move |_| Reply::Text(answer));
    let lyrics = provider.lyrics(&song()).unwrap().unwrap();
    assert_eq!(mock.last().path, "/Audio/t1/Lyrics");
    let word = |start_ms, end_ms, text: &str| LyricWord {
        start_ms,
        end_ms: Some(end_ms),
        text: text.into(),
    };
    let line = |start_ms, text: &str, words| LyricLine {
        start_ms: Some(start_ms),
        text: text.into(),
        words,
    };
    let hello = vec![word(3000, 3300, "Hello"), word(3350, 3600, "world")];
    assert_eq!(
        lyrics,
        Lyrics {
            synced: true,
            offset_ms: 250,
            source: LyricsSource::Server,
            language: None,
            lines: vec![
                line(3000, "Hello world", Some(hello)),
                line(6250, "", None),
                line(9500, "Second line", None),
            ],
        }
    );
}

#[test]
fn unsynced_and_missing_lyrics() {
    let (mock, provider) = connected();
    mock.json(json!({
        "Metadata": {},
        "Lyrics": [{ "Text": "One" }, { "Text": "  " }, { "Text": "Two", "Start": null }]
    }));
    let lyrics = provider.lyrics(&song()).unwrap().unwrap();
    assert_eq!((lyrics.synced, lyrics.offset_ms), (false, 0));
    let line = |text: &str| LyricLine {
        text: text.into(),
        ..LyricLine::default()
    };
    assert_eq!(lyrics.lines, vec![line("One"), line(""), line("Two")]);

    mock.respond(|_| Reply::Status(404));
    assert_eq!(provider.lyrics(&song()), Ok(None));
    mock.json(json!({ "Metadata": {}, "Lyrics": [] }));
    assert_eq!(provider.lyrics(&song()), Ok(None));
    mock.respond(|_| Reply::Status(500));
    let error = provider.lyrics(&song()).unwrap_err();
    assert_eq!((error.kind, error.code), (ErrorKind::Server, Some(500)));
}

#[test]
fn original_files_are_streamed_and_downloaded_with_header_authentication() {
    let (mock, provider) = connected();
    let original = StreamQuality::default();
    let source = provider.stream_source(&song(), original).unwrap();
    assert_eq!(
        source.url,
        format!("{}/Audio/t1/stream?static=true&mediaSourceId=t1", mock.url)
    );
    assert_eq!(source.headers[0].0, "Authorization");
    assert!(
        source.headers[0]
            .1
            .ends_with(&format!("Token=\"{SECRET}\""))
    );
    assert_eq!(source.cache_key, "srv1:t1:raw:0");
    assert_eq!(source.container.as_deref(), Some("flac"));
    assert!(!source.transcoded && source.time_offset.is_none());

    let download = provider.download_source(&song(), original).unwrap();
    assert_eq!(download.url, format!("{}/Items/t1/Download", mock.url));
    assert_eq!(download.cache_key, "srv1:t1:raw:0");
    assert_eq!(download.headers, source.headers);
    assert!(mock.calls().is_empty());
}

#[test]
fn a_bitrate_limit_transcodes_through_the_universal_endpoint() {
    let (mock, provider) = connected();
    let quality = |kbps, format| StreamQuality {
        max_bit_rate_kbps: Some(kbps),
        format,
    };
    let source = provider
        .stream_source(&song(), quality(128, Some("opus")))
        .unwrap();
    let address = url::Url::parse(&source.url).unwrap();
    assert_eq!(address.path(), "/Audio/t1/universal");
    let params: HashMap<String, String> = address.query_pairs().into_owned().collect();
    assert_params(
        &params,
        &[
            ("userId", "user1"),
            ("mediaSourceId", "t1"),
            ("audioCodec", "opus"),
            ("transcodingContainer", "ogg"),
            ("transcodingProtocol", "http"),
            ("audioBitRate", "128000"),
            ("maxStreamingBitrate", "128000"),
        ],
    );
    assert!(!params.contains_key("container"));
    assert!(source.transcoded);
    assert_eq!(source.container.as_deref(), Some("ogg"));
    assert_eq!(source.cache_key, "srv1:t1:opus:128");
    assert_eq!(
        source.time_offset,
        Some(TimeOffsetParam {
            param: "startTimeTicks".into(),
            unit: TimeOffsetUnit::Ticks,
        })
    );
    assert!(source.headers[0].1.contains(SECRET));
    assert!(!source.url.contains(SECRET) && !source.cache_key.contains(SECRET));

    let mp3 = provider.stream_source(&song(), quality(192, None)).unwrap();
    assert!(mp3.url.contains("audioCodec=mp3"));
    assert_eq!(mp3.cache_key, "srv1:t1:mp3:192");
    let zero = provider.stream_source(&song(), quality(0, None)).unwrap();
    assert!(!zero.transcoded);
    let aac = provider
        .download_source(&song(), quality(96, Some("aac")))
        .unwrap();
    assert!(
        aac.url
            .starts_with(&format!("{}/Audio/t1/universal?", mock.url))
    );
    assert_eq!(
        (aac.transcoded, aac.cache_key.as_str()),
        (true, "srv1:t1:aac:96")
    );
}

#[test]
fn cover_addresses_carry_no_credentials() {
    let (mock, provider) = connected();
    let cover = |cover: &str, size| provider.cover_url(&cover.to_owned(), size);
    let image = format!("{}/Items/al1/Images/Primary", mock.url);
    assert_eq!(
        cover("al1:tg", Some(300)),
        format!("{image}?fillWidth=300&fillHeight=300&quality=90&tag=tg")
    );
    assert_eq!(cover("al1", None), format!("{image}?quality=90"));
    assert!(!cover("al1:tg", None).contains(SECRET));
    assert_eq!(
        cover("data:image/png;base64,AA", None),
        "data:image/png;base64,AA"
    );
}

#[test]
fn playback_is_reported_in_ticks() {
    let (mock, provider) = connected();
    mock.respond(|_| Reply::NoContent);
    let report = |event| provider.report_playback(&event).unwrap();
    let track_id = || "t1".to_owned();

    report(PlaybackEvent::Start {
        track_id: track_id(),
        position_ms: 0,
    });
    assert_eq!(mock.last().path, "/Sessions/Playing");
    assert_eq!(
        mock.last().body,
        Some(json!({ "ItemId": "t1", "MediaSourceId": "t1", "PositionTicks": 0, "CanSeek": true }))
    );
    report(PlaybackEvent::Progress {
        track_id: track_id(),
        position_ms: 12_345,
        paused: true,
    });
    assert_eq!(mock.last().path, "/Sessions/Playing/Progress");
    assert_eq!(
        mock.last().body,
        Some(
            json!({ "ItemId": "t1", "MediaSourceId": "t1", "PositionTicks": 123_450_000,
                     "IsPaused": true, "CanSeek": true })
        )
    );
    report(PlaybackEvent::Stop {
        track_id: track_id(),
        position_ms: 200_500,
    });
    assert_eq!(mock.last().method, "POST");
    assert_eq!(mock.last().path, "/Sessions/Playing/Stopped");
    assert_eq!(
        mock.last().body,
        Some(json!({ "ItemId": "t1", "MediaSourceId": "t1", "PositionTicks": 2_005_000_000_u64 }))
    );
    // Jellyfin counts the play on "stopped".
    report(PlaybackEvent::Scrobble {
        track_id: track_id(),
        played_at: 0,
    });
    assert_eq!(mock.calls().len(), 3);
}

#[test]
fn statuses_become_errors_without_the_token() {
    let (mock, provider) = connected();
    for (status, kind) in [
        (401, ErrorKind::Auth),
        (403, ErrorKind::Auth),
        (404, ErrorKind::NotFound),
        (500, ErrorKind::Server),
    ] {
        mock.respond(move |_| Reply::Status(status));
        let error = provider.album("al1").unwrap_err();
        assert_eq!((error.kind, error.code), (kind, Some(status.into())));
        assert!(!error.message.contains(SECRET));
    }
    mock.respond(|_| Reply::Text("<html></html>"));
    let error = provider.track("t1").unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidResponse);
}

// --- The local dev server (devservers/), skipped when it is not there ------------------------------

/// Address, user and password, from the dev server file or the environment.
fn dev_server() -> Option<(String, String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    // The second place is for worktrees under `.worktrees/`.
    let from_file = ["../..", "../../../.."].iter().find_map(|up| {
        let file = root.join(up).join("devservers/test-servers.json");
        let all: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
        let text = |key: &str| all["jellyfin"][key].as_str().map(str::to_owned);
        Some((text("url")?, text("username")?, text("password")?))
    });
    from_file.or_else(|| {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        Some((
            var("MUSIFY_JELLYFIN_URL")?,
            var("MUSIFY_JELLYFIN_USER")?,
            var("MUSIFY_JELLYFIN_PASSWORD")?,
        ))
    })
}

/// Status, content type and the first bytes of a media address.
fn fetch(url: &str, headers: &[(String, String)], range: Option<&str>) -> (u16, String, Vec<u8>) {
    let mut headers = headers.to_vec();
    if let Some(range) = range {
        headers.push(("Range".into(), range.into()));
    }
    let request = Request {
        headers,
        ..Request::default()
    };
    let response = http::send(url, request).unwrap();
    let status = response.status().as_u16();
    let kind = response.headers().get("content-type");
    let kind = kind.and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let mut start = Vec::new();
    response.take(1024).read_to_end(&mut start).unwrap();
    (status, kind, start)
}

#[test]
fn dev_server_round_trip() {
    let Some((url, username, password)) = dev_server() else {
        return;
    };
    let quick = Request {
        timeout: Some(Duration::from_millis(1500)),
        ..Request::default()
    };
    let info = format!("{url}/System/Info/Public");
    if http::send_ok(&info, quick).is_err() {
        return;
    }
    let setup = setup();
    let probe = setup
        .factory
        .probe(&url)
        .unwrap()
        .expect("a Jellyfin server");
    assert!(probe.server_version.is_some());
    // Jellyfin invalidates earlier tokens of a device on every login, so log in only once.
    let session = setup
        .factory
        .login(&input(&url, &username, &password, None), &probe)
        .unwrap();
    assert_eq!(session.secret.len(), 32);
    let wrong = input(&url, &username, "definitely-wrong", None);
    let error = setup.factory.login(&wrong, &probe).err().unwrap();
    assert_eq!(error.kind, ErrorKind::Auth);
    let provider = setup
        .factory
        .connect(&session.server, &session.secret)
        .unwrap();

    let options = |size| AlbumListOptions {
        size: Some(size),
        ..AlbumListOptions::default()
    };
    let albums = provider
        .album_list(AlbumListType::AlphabeticalByName, &options(50))
        .unwrap();
    let names: Vec<String> = albums.iter().map(|a| a.name.to_lowercase()).collect();
    assert!(!names.is_empty() && names.is_sorted(), "{names:?}");
    let tracks: Vec<Arc<Track>> = albums
        .iter()
        .flat_map(|a| provider.album(&a.id).unwrap().tracks)
        .collect();
    assert!(tracks.len() >= 40);
    assert!(tracks[0].duration_ms > 1000);
    assert!(tracks[0].format.sample_rate > Some(0));
    for kind in [
        AlbumListType::RecentlyPlayed,
        AlbumListType::RecentlyAdded,
        AlbumListType::MostPlayed,
        AlbumListType::Random,
        AlbumListType::Starred,
        AlbumListType::HighestRated,
    ] {
        provider.album_list(kind, &options(5)).unwrap();
    }
    let jazz = AlbumListOptions {
        genre: Some("Jazz".into()),
        ..AlbumListOptions::default()
    };
    let year = AlbumListOptions {
        from_year: Some(2018),
        to_year: Some(2018),
        ..AlbumListOptions::default()
    };
    for (kind, options) in [
        (AlbumListType::ByGenre, jazz),
        (AlbumListType::ByYear, year),
    ] {
        assert!(!provider.album_list(kind, &options).unwrap().is_empty());
    }

    let artists = provider.artists().unwrap();
    assert!(!provider.artist(&artists[0].id).unwrap().albums.is_empty());
    provider.artist_info(&artists[0].id).unwrap();
    assert!(!provider.genres().unwrap().is_empty());
    let limits = SearchLimits::default();
    assert!(!provider.search("a", limits).unwrap().tracks.is_empty());
    let five = RandomOptions {
        size: Some(5),
        ..RandomOptions::default()
    };
    assert_eq!(provider.random_tracks(&five).unwrap().len(), 5);
    assert!(
        !provider
            .similar_tracks(&tracks[0].id, 5)
            .unwrap()
            .is_empty()
    );
    assert_eq!(provider.track(&tracks[0].id).unwrap().id, tracks[0].id);
    assert!(provider.album("00000000000000000000000000000000").is_err());

    let lyrics = tracks
        .iter()
        .find_map(|t| provider.lyrics(t).unwrap())
        .expect("a track with lyrics on the dev server");
    assert!(lyrics.synced && lyrics.lines.len() > 1);
    assert!(lyrics.lines.iter().map(|l| l.start_ms).is_sorted());

    dev_media(provider.as_ref(), &tracks);
    dev_playlist(provider.as_ref(), &tracks[..5]);
}

fn dev_media(provider: &dyn MusicProvider, tracks: &[Arc<Track>]) {
    let flac = |t: &&Arc<Track>| t.format.container.as_deref() == Some("flac");
    let track = tracks.iter().find(flac).unwrap_or(&tracks[0]);
    let original = StreamQuality::default();
    let source = provider.stream_source(track, original).unwrap();
    let (status, kind, start) = fetch(&source.url, &source.headers, Some("bytes=0-1023"));
    assert!(matches!(status, 200 | 206) && kind.starts_with("audio/"));
    if flac(&track) {
        assert!(start.starts_with(b"fLaC"));
    }
    let download = provider.download_source(track, original).unwrap();
    let (status, ..) = fetch(&download.url, &download.headers, Some("bytes=0-15"));
    assert!(matches!(status, 200 | 206));

    for format in ["mp3", "opus"] {
        let quality = StreamQuality {
            max_bit_rate_kbps: Some(128),
            format: Some(format),
        };
        let source = provider.stream_source(track, quality).unwrap();
        let (status, kind, start) = fetch(&source.url, &source.headers, None);
        assert_eq!(status, 200);
        assert!(kind.starts_with("audio/") && !start.is_empty(), "{kind}");
        // From half a minute in.
        let seeked = format!("{}&startTimeTicks=300000000", source.url);
        assert_eq!(fetch(&seeked, &source.headers, None).0, 200);
    }

    let cover = tracks.iter().find_map(|t| t.cover.as_ref()).unwrap();
    let (status, kind, _) = fetch(&provider.cover_url(cover, Some(128)), &[], None);
    assert!(status == 200 && kind.starts_with("image/"));
}

fn dev_playlist(provider: &dyn MusicProvider, picks: &[Arc<Track>]) {
    let picked: Vec<String> = picks.iter().map(|t| t.id.clone()).collect();
    let name = format!("musify-it-{}", std::process::id());
    let playlist = provider.create_playlist(&name, &picked).unwrap();
    let id = playlist.id.as_str();
    // The playlist is removed again even if a check fails.
    let checks = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let tracks_of = || provider.playlist(id).unwrap().tracks;
        let created = tracks_of();
        assert_eq!(ids(created.iter().map(|t| &t.id)), ids(&picked));
        let reversed: Vec<Arc<Track>> = created.into_iter().rev().collect();
        provider.reorder_playlist(id, &reversed).unwrap();
        let after = tracks_of();
        assert_eq!(
            ids(after.iter().map(|t| &t.id)),
            ids(reversed.iter().map(|t| &t.id))
        );
        provider.remove_from_playlist(id, &[0]).unwrap();
        assert_eq!(tracks_of().len(), 4);
        provider.add_to_playlist(id, &picked[..1]).unwrap();
        assert_eq!(tracks_of().len(), 5);
        let changes = PlaylistChanges {
            name: Some("musify-it-renamed".into()),
            public: Some(true),
            ..PlaylistChanges::default()
        };
        provider.update_playlist(id, &changes).unwrap();
        let renamed = provider.playlist(id).unwrap().playlist;
        assert_eq!(renamed.name, "musify-it-renamed");
        assert!(renamed.public);
        assert!(provider.playlists().unwrap().iter().any(|p| p.id == id));
    }));
    provider.delete_playlist(id).unwrap();
    if let Err(panic) = checks {
        std::panic::resume_unwind(panic);
    }
    assert!(provider.playlists().unwrap().iter().all(|p| p.id != id));
}
