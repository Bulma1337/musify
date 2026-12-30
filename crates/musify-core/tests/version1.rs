//! The files of an installed version 1 (`fixtures/version1`, written by its own code with every
//! value changed from its default) have to come through the update without a loss.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use musify_core::custom_covers::CustomCovers;
use musify_core::layout::{Layout, RightPanel};
use musify_core::library::store::LibraryStore;
use musify_core::lyrics::timing::lyrics_offset;
use musify_core::model::{ServerConfig, Track};
use musify_core::persist::Persist;
use musify_core::player::Provider;
use musify_core::player::{Environment, PlaybackSettings, Player};
use musify_core::settings::{Settings, load_language};
use serde_json::Value;

/// The folder of version 1, in a copy that may be written to.
fn installed() -> (tempfile::TempDir, Persist) {
    let dir = tempfile::tempdir().unwrap();
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/version1");
    for file in fs::read_dir(from).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), dir.path().join(file.file_name())).unwrap();
    }
    let persist = Persist::new(dir.path().into());
    (dir, persist)
}

/// Everything in `old` is also in `new`. Numbers may be written differently (1 and 1.0).
fn assert_kept(at: &str, old: &Value, new: &Value) {
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => {
            for (key, value) in old {
                let kept = new.get(key).unwrap_or(&Value::Null);
                assert_kept(&format!("{at}.{key}"), value, kept);
            }
        }
        (Value::Array(old), Value::Array(new)) => {
            assert_eq!(old.len(), new.len(), "entries of {at}");
            for (i, (old, new)) in old.iter().zip(new).enumerate() {
                assert_kept(&format!("{at}[{i}]"), old, new);
            }
        }
        (Value::Number(old), Value::Number(new)) => {
            let (old, new) = (old.as_f64().unwrap(), new.as_f64().unwrap());
            assert!((old - new).abs() < 1e-6, "{at}: {old} became {new}");
        }
        _ => assert_eq!(old, new, "{at}"),
    }
}

struct Alone;

impl Environment for Alone {
    fn provider(&self) -> Option<Provider> {
        None
    }
    fn local_path(&self, _: &Track) -> Option<PathBuf> {
        None
    }
    fn settings(&self) -> PlaybackSettings {
        PlaybackSettings::default()
    }
    fn now(&self) -> i64 {
        1_800_000_000_000
    }
}

#[test]
fn every_setting_is_kept() {
    let (_dir, persist) = installed();
    let (old, _) = persist
        .read_state("settings.json", "musify.settings")
        .unwrap();
    let new = serde_json::to_value(Settings::load(&persist)).unwrap();
    assert_eq!(
        old.as_object().unwrap().len(),
        new.as_object().unwrap().len()
    );
    assert_kept("settings", &old, &new);
    assert_eq!(load_language(&persist).as_deref(), Some("pl"));
}

#[test]
fn servers_pins_folders_and_pictures_are_kept() {
    let (_dir, persist) = installed();
    let old: Value = persist.read("servers.json", "servers").unwrap();
    let new: Vec<ServerConfig> = serde_json::from_value(old.clone()).unwrap();
    assert_kept("servers", &old, &serde_json::to_value(new).unwrap());

    let (old, _) = persist
        .read_state("library.json", "musify.library")
        .unwrap();
    LibraryStore::load(&persist).save(&persist);
    persist.flush();
    let (new, _) = persist
        .read_state("library.json", "musify.library")
        .unwrap();
    assert_kept("library", &old, &new);

    assert!(CustomCovers::load(persist).has("srv-1", "pl-1"));
}

#[test]
fn panels_zoom_and_lyrics_offsets_are_kept() {
    let (_dir, persist) = installed();
    let layout = Layout::load(&persist);
    assert_eq!(layout.library_width, 410.);
    assert_eq!(layout.right_width, 395.);
    assert_eq!(layout.zoom, 1.1);
    assert_eq!(layout.right_panel, Some(RightPanel::Queue));
    assert!(!layout.mini_on_top);
    assert_eq!(lyrics_offset(&persist, "track-7"), -300);
}

#[test]
fn queue_position_and_volume_are_kept() {
    let (dir, persist) = installed();
    let (old, _) = persist.read_state("player.json", "musify.player").unwrap();
    let mut player = Player::new(Arc::new(Alone), persist.clone());
    assert_eq!(player.track().unwrap().title, "Titel 1");
    assert_eq!(player.position_ms(), 12_346);
    assert_eq!(player.volume().level, 0.35);
    assert!(player.volume().muted && !player.is_playing());

    // Any change writes the queue again, in the shape version 1 used.
    player.toggle_mute();
    persist.flush();
    let again = Persist::new(dir.path().into());
    let (mut new, _) = again.read_state("player.json", "musify.player").unwrap();
    new["muted"] = true.into();
    new["positionMs"] = old["positionMs"].clone();
    assert_kept("player", &old, &new);
}
