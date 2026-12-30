# Musify native: architecture and porting rules

Musify 2 is one Rust program without a WebView. The window is drawn with GPUI (GPU, DirectWrite). The look and
behavior stay **exactly** those of Musify 1.x; the TypeScript in `src/` is the reference until everything is ported.

## Crates

| Crate                    | What                                                                                            | May use     |
| ------------------------ | ----------------------------------------------------------------------------------------------- | ----------- |
| `crates/musify-audio`    | Audio engine (unchanged)                                                                        | –           |
| `crates/musify-cast`     | Network speakers (unchanged)                                                                    | audio       |
| `crates/musify-core`     | Servers, session, player state, settings, downloads, history, languages. No window, no GPUI     | audio, cast |
| `crates/musify-platform` | Windows integration: tray, taskbar buttons, media keys, hotkeys, notifications, Discord, update | core        |
| `crates/musify-ui`       | Design system for GPUI: tokens, controls, menus, dialogs, lists, covers, charts                 | core        |
| `app`                    | The program: windows, pages, wiring                                                             | all         |

## How things run

- **UI thread:** GPUI entities hold what is shown. Nothing on it may block: no requests, files, database, locks held
  by slow code.
- **I/O threads:** `musify_core::io::run` (requests, files, database) and `run_cover` (images). Server calls are plain
  blocking functions; the UI gets the result through a channel and updates its entity.
- **Audio threads:** inside `musify-audio`; never touched from here.
- **Player:** `musify_core::player::Player` is a state machine. User actions and engine events go in, state changes and
  `Effect`s (commands to the engine or speaker, reports to the server, history entries, messages) come out. Nothing else
  changes playback state, so there is no loop between UI and engine.

## Data that must survive the update from 1.x

Same identifier, folders, files and keys (`paths.rs`, `persist.rs`): `settings.json`, `servers.json`, `player.json`,
`library.json`, `covers.json`, `device.json`, the database `musify.db` with its migrations, the downloads folder, the
audio cache, and the keyring service `io.github.bulma1337.musify` with accounts `server:<id>`.

## Porting rules

1. A module replaces a TypeScript file one to one: `src/features/lyrics/lrc.ts` → `crates/musify-core/src/lyrics/lrc.rs`.
   Same names in snake_case, same behavior, constants and edge cases. Differences only where Rust makes them pointless
   or where the reference has a bug; say so in the result.
2. Port the tests as well (`*.test.ts` → `#[cfg(test)] mod tests` in the same file, or `tests/` for whole-module tests).
   They prove that the behavior is the same. Fixtures go to `crates/<crate>/tests/fixtures/`.
3. Types from `musify_core::model` and `provider`; never invent a second `Track`. Lists of tracks are
   `Tracks = Vec<Arc<Track>>`. Parameters borrow (`&str`, `&[T]`), results are owned, "undefined/null" is `Option`.
   Points in time are `i64` ms since the epoch, durations and positions `u64` ms. Errors are `ProviderError` or a small
   `thiserror` enum, never `String` in new code.
4. `musify-core` returns data, not texts. Texts come from `i18n` in the UI. Never log or store URLs with credentials;
   log `http::redact_url(url)`.
5. No `unwrap`/`expect` on anything that comes from outside (server, files, user). Locks (`parking_lot`) are held
   shortly and never while calling a callback, a server or the disk.
6. Comments in English say why, not what. Module docs (`//!`) at the top of every file. Same comment density as the
   existing Rust code. `cargo clippy` clean, `rustfmt` style, files below about 800 lines.
7. Dependencies: only those already in the crate's `Cargo.toml`. If one is really missing, say so in the result
   (license must be MIT/Apache/BSD/ISC/Zlib/MPL-2.0/Unicode; no GPL/LGPL).
