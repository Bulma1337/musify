//! Updates from GitHub Releases: looks into `latest.json`, downloads the installer, checks its
//! signature and starts it. File format, key and installer options are those of version 1.

use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use minisign_verify::{PublicKey, Signature};
use musify_core::http;
use semver::Version;
use serde::Deserialize;
use windows::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};

/// Where version 1 looked, too; GitHub redirects it to the newest release.
const ENDPOINT: &str = "https://github.com/Bulma1337/musify/releases/latest/download/latest.json";
/// The base64 of the minisign public key file, as in version 1. Releases are signed with its
/// private half; changing it would cut installed copies off from updates.
const PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDlGQTBGM0U1MjRDMUQyNTAKUldSUTBzRWs1Zk9nbnpuMFRtWGJYa3d6aWFXWU1ZZ3dTV20zZFBoVUw0YmhtWW05TkppQVQySS8K";
const PLATFORM: &str = "windows-x86_64";
/// Passive (progress bar only), keep the user's shortcuts.
const INSTALLER_ARGS: [&str; 2] = ["/P", "/UPDATE"];
/// Start Musify afterwards.
const RESTART_ARG: &str = "/R";
/// Names of the files this module writes; only those are ever removed.
const FILE_PREFIX: &str = "Musify_";
const FILE_SUFFIX: &str = "_x64-setup.exe";
const PART_SUFFIX: &str = ".part";
/// Far above any real size; protects memory and disk against endless answers.
const MAX_MANIFEST: u64 = 1024 * 1024;
const MAX_INSTALLER: u64 = 512 * 1024 * 1024;
/// The default of 20 s for a whole request is too short for an installer on a slow line.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("{0}")]
    Network(String),
    #[error("the update information is not valid: {0}")]
    Invalid(String),
    #[error("the signature of the update is wrong")]
    Signature,
    #[error("{0}")]
    File(#[from] std::io::Error),
}

/// A newer version.
#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: String,
    /// Release notes (Markdown).
    pub notes: Option<String>,
    pub url: String,
    pub signature: String,
}

/// An installer that was downloaded completely and has the right signature.
#[derive(Clone, Debug)]
pub struct Downloaded {
    pub version: String,
    pub installer: PathBuf,
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    notes: Option<String>,
    /// Read one by one, so an odd entry of another system does not spoil ours.
    #[serde(default)]
    platforms: HashMap<String, serde_json::Value>,
}

#[derive(Deserialize)]
struct Platform {
    url: String,
    signature: String,
}

/// Looks for a version newer than `current`. Blocks.
pub fn check(current: &str) -> Result<Option<Update>, UpdateError> {
    check_at(ENDPOINT, current).inspect_err(|e| log::warn!("looking for updates failed: {e}"))
}

fn check_at(endpoint: &str, current: &str) -> Result<Option<Update>, UpdateError> {
    let response = http::send_ok(endpoint, http::Request::default())
        .map_err(|e| UpdateError::Network(e.to_string()))?;
    let mut body = Vec::new();
    response
        .take(MAX_MANIFEST)
        .read_to_end(&mut body)
        .map_err(|_| UpdateError::Network("reading the update information failed".into()))?;
    parse_manifest(&body, current)
}

fn parse_version(text: &str) -> Result<Version, UpdateError> {
    // Release tags start with a "v"; Tauri accepted that as well.
    let text = text.trim();
    Version::parse(text.strip_prefix('v').unwrap_or(text))
        .map_err(|e| UpdateError::Invalid(format!("version: {e}")))
}

fn parse_manifest(json: &[u8], current: &str) -> Result<Option<Update>, UpdateError> {
    let mut manifest: Manifest =
        serde_json::from_slice(json).map_err(|e| UpdateError::Invalid(e.to_string()))?;
    let version = parse_version(&manifest.version)?;
    if version <= parse_version(current)? {
        return Ok(None);
    }
    let entry = manifest
        .platforms
        .remove(PLATFORM)
        .ok_or_else(|| UpdateError::Invalid(format!("nothing for {PLATFORM}")))?;
    let platform: Platform =
        serde_json::from_value(entry).map_err(|e| UpdateError::Invalid(e.to_string()))?;
    Ok(Some(Update {
        version: version.to_string(),
        notes: manifest.notes,
        url: platform.url,
        signature: platform.signature,
    }))
}

/// Downloads an update into `dir` and checks it. `progress` gets 0…1, or `None` while the size is
/// not known. Blocks.
pub fn download(
    update: &Update,
    dir: &std::path::Path,
    progress: impl FnMut(Option<f32>),
) -> Result<Downloaded, UpdateError> {
    download_with_key(update, dir, PUBLIC_KEY, progress)
        .inspect_err(|e| log::warn!("downloading the update failed: {e}"))
}

fn download_with_key(
    update: &Update,
    dir: &Path,
    public_key: &str,
    mut progress: impl FnMut(Option<f32>),
) -> Result<Downloaded, UpdateError> {
    // The parsed form has no characters that could leave the folder.
    let version = parse_version(&update.version)?;
    // Both are read first: a broken one should not cost a download.
    let key = PublicKey::decode(&unwrap_base64(public_key)?).map_err(|_| UpdateError::Signature)?;
    let signature = Signature::decode(&unwrap_base64(&update.signature)?)
        .map_err(|_| UpdateError::Signature)?;

    fs::create_dir_all(dir)?;
    remove_old(dir);
    let name = format!("{FILE_PREFIX}{version}{FILE_SUFFIX}");
    let installer = dir.join(&name);
    let part = dir.join(format!("{name}{PART_SUFFIX}"));

    let request = http::Request {
        timeout: Some(DOWNLOAD_TIMEOUT),
        ..Default::default()
    };
    let response =
        http::send_ok(&update.url, request).map_err(|e| UpdateError::Network(e.to_string()))?;
    let total = response.content_length().filter(|&n| n > 0);

    let result = fetch_and_verify(response, total, &part, &key, &signature, &mut progress)
        .and_then(|()| fs::rename(&part, &installer).map_err(UpdateError::from));
    if let Err(error) = result {
        if let Err(e) = fs::remove_file(&part)
            && e.kind() != ErrorKind::NotFound
        {
            log::warn!("the unfinished update could not be removed: {e}");
        }
        return Err(error);
    }
    Ok(Downloaded {
        version: version.to_string(),
        installer,
    })
}

fn fetch_and_verify(
    source: impl Read,
    total: Option<u64>,
    part: &Path,
    key: &PublicKey,
    signature: &Signature,
    progress: &mut impl FnMut(Option<f32>),
) -> Result<(), UpdateError> {
    let mut file = fs::File::create(part)?;
    copy_with_progress(source, &mut file, total, progress)?;
    file.sync_all()?;
    drop(file);
    // Checked from the disk, so what counts is what will be started. The legacy form of
    // signatures is allowed as Tauri allowed it; it needs the whole file at once.
    let data = fs::read(part)?;
    key.verify(&data, signature, true)
        .map_err(|_| UpdateError::Signature)
}

/// Tauri stores minisign's text files as base64, to fit them into one JSON string.
fn unwrap_base64(text: &str) -> Result<String, UpdateError> {
    let bytes = STANDARD
        .decode(text.trim())
        .map_err(|_| UpdateError::Signature)?;
    String::from_utf8(bytes).map_err(|_| UpdateError::Signature)
}

/// Copies and reports every full percent, so the UI is not flooded.
fn copy_with_progress(
    mut source: impl Read,
    target: &mut impl Write,
    total: Option<u64>,
    progress: &mut impl FnMut(Option<f32>),
) -> Result<u64, UpdateError> {
    let too_large = || UpdateError::Invalid("the installer is too large".into());
    if total.is_some_and(|n| n > MAX_INSTALLER) {
        return Err(too_large());
    }
    progress(total.map(|_| 0.0));
    let mut buffer = vec![0; 64 * 1024];
    let (mut done, mut shown) = (0u64, 0u64);
    loop {
        let count = match source.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            // reqwest's own text can contain the address.
            Err(_) => return Err(UpdateError::Network("the download broke off".into())),
        };
        target.write_all(&buffer[..count])?;
        done += count as u64;
        if done > MAX_INSTALLER {
            return Err(too_large());
        }
        if let Some(total) = total {
            let percent = (done.saturating_mul(100) / total).min(100);
            if percent > shown {
                shown = percent;
                progress(Some((done as f64 / total as f64).min(1.0) as f32));
            }
        }
    }
    if total.is_some_and(|n| done < n) {
        return Err(UpdateError::Network("the download is incomplete".into()));
    }
    Ok(done)
}

/// Removes installers of earlier updates. Other files in the folder are left alone.
fn remove_old(dir: &Path) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            log::warn!("old updates could not be listed: {e}");
            return;
        }
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let stem = name.strip_suffix(PART_SUFFIX).unwrap_or(name);
        if stem.starts_with(FILE_PREFIX)
            && stem.ends_with(FILE_SUFFIX)
            && let Err(e) = fs::remove_file(entry.path())
        {
            log::warn!("an old update could not be removed: {e}");
        }
    }
}

/// Starts the installer, which waits for Musify to close and, with `restart`, starts the new
/// version. The app has to exit right afterwards.
pub fn install(update: &Downloaded, restart: bool) -> Result<(), UpdateError> {
    Command::new(&update.installer)
        .args(INSTALLER_ARGS)
        .args(restart.then_some(RESTART_ARG))
        // It has to live on after Musify has ended.
        .creation_flags(DETACHED_PROCESS.0 | CREATE_NEW_PROCESS_GROUP.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| {
            log::warn!("the update could not be started: {e}");
            UpdateError::File(e)
        })
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Cursor};
    use std::net::TcpListener;

    use super::*;

    // Test vector of minisign-verify: the signature of the four bytes "test".
    const TEST_KEY: &str = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
    const TEST_SIGNATURE: &str = "untrusted comment: signature from minisign secret key
RUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=
trusted comment: timestamp:1556193335\tfile:test
y/rUw2y8/hOUYjZU71eHp/Wo1KZ40fGy2VJEDl34XMJM+TX48Ss/17u3IvIfbVR1FkZZSNCisQbuQY+bHwhEBg==";

    fn test_key() -> String {
        STANDARD.encode(format!("untrusted comment: test key\n{TEST_KEY}\n"))
    }

    fn manifest(version: &str, platform: &str) -> String {
        format!(
            r#"{{"version":"{version}","notes":"New","pub_date":"2026-01-01T00:00:00Z",
            "platforms":{{"darwin-aarch64":{{"odd":true}},
            "{platform}":{{"url":"https://example.test/setup.exe","signature":"c2ln"}}}}}}"#
        )
    }

    /// Answers one request with `body` and returns the address.
    fn serve(body: &'static [u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            let mut stream = reader.into_inner();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
        });
        format!("http://{address}/setup.exe")
    }

    fn update(url: String) -> Update {
        Update {
            version: "2.0.0".into(),
            notes: None,
            url,
            signature: STANDARD.encode(TEST_SIGNATURE),
        }
    }

    #[test]
    fn newer_versions_are_offered() {
        let json = manifest("v2.0.0", PLATFORM);
        let found = parse_manifest(json.as_bytes(), "1.10.0").unwrap().unwrap();
        assert_eq!(found.version, "2.0.0");
        assert_eq!(found.notes.as_deref(), Some("New"));
        assert_eq!(found.url, "https://example.test/setup.exe");
        assert_eq!(found.signature, "c2ln");
    }

    #[test]
    fn versions_are_compared_by_semver() {
        let newer = |latest: &str, current: &str| {
            parse_manifest(manifest(latest, PLATFORM).as_bytes(), current)
                .unwrap()
                .is_some()
        };
        assert!(newer("1.10.0", "1.9.0"));
        assert!(newer("2.0.0", "2.0.0-beta.1"));
        assert!(!newer("2.0.0-beta.1", "2.0.0"));
        assert!(!newer("1.2.2", "1.2.2"));
        assert!(!newer("1.2.1", "1.2.2"));
    }

    #[test]
    fn bad_information_is_an_error() {
        for json in [
            "not json".to_owned(),
            "{}".to_owned(),
            manifest("next", PLATFORM),
            manifest("2.0.0", "linux-x86_64"),
            r#"{"version":"2.0.0","platforms":{"windows-x86_64":{"url":"x"}}}"#.to_owned(),
        ] {
            let result = parse_manifest(json.as_bytes(), "1.0.0");
            assert!(matches!(result, Err(UpdateError::Invalid(_))), "{json}");
        }
    }

    #[test]
    fn the_built_in_key_is_readable() {
        assert!(PublicKey::decode(&unwrap_base64(PUBLIC_KEY).unwrap()).is_ok());
    }

    #[test]
    fn progress_ends_at_one() {
        let data = vec![7u8; 200_000];
        let mut seen = Vec::new();
        let mut copy = Vec::new();
        let total = Some(data.len() as u64);
        copy_with_progress(Cursor::new(&data), &mut copy, total, &mut |p| seen.push(p)).unwrap();
        assert_eq!(copy, data);
        assert_eq!(seen.first(), Some(&Some(0.0)));
        assert_eq!(seen.last(), Some(&Some(1.0)));
        assert!(seen.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn unknown_and_wrong_sizes() {
        let mut seen = Vec::new();
        copy_with_progress(Cursor::new(b"abc"), &mut Vec::new(), None, &mut |p| {
            seen.push(p);
        })
        .unwrap();
        assert_eq!(seen, [None]);
        let short = copy_with_progress(Cursor::new(b"abc"), &mut Vec::new(), Some(4), &mut |_| {});
        assert!(matches!(short, Err(UpdateError::Network(_))));
    }

    #[test]
    fn a_signed_download_replaces_old_ones() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("Musify_1.0.0_x64-setup.exe");
        let other = dir.path().join("keep.txt");
        fs::write(&old, b"old").unwrap();
        fs::write(&other, b"keep").unwrap();
        let url = serve(b"test");
        let done = download_with_key(&update(url), dir.path(), &test_key(), |_| {}).unwrap();
        assert_eq!(done.version, "2.0.0");
        assert_eq!(fs::read(&done.installer).unwrap(), b"test");
        assert!(!old.exists() && other.exists());
    }

    #[test]
    fn a_wrong_signature_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let url = serve(b"Test");
        let result = download_with_key(&update(url), dir.path(), &test_key(), |_| {});
        assert!(matches!(result, Err(UpdateError::Signature)));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn unreadable_signatures_are_rejected_before_downloading() {
        let dir = tempfile::tempdir().unwrap();
        let mut broken = update("http://127.0.0.1:1/".into());
        broken.signature = "not base64!".into();
        let result = download_with_key(&broken, dir.path(), &test_key(), |_| {});
        assert!(matches!(result, Err(UpdateError::Signature)));
    }
}
