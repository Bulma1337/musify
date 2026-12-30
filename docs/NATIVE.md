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

## Building the UI

`app/src/pages/album.rs` is the model for a page, `app/src/media/track_list.rs` for a bigger component. Before writing
anything look for it in `crates/musify-ui/src` (controls without knowledge of the app) and `app/src/media` (covers,
cards, page headers, track lists, menus, download buttons). Both are complete for what the pages need.

### Views and state

- A **page or region** is a struct that implements `Render`, made with `cx.new(…)`. It owns its scroll position
  (`Scroll`), text fields (`Entity<InputState>`), open tabs and so on. In `new` it calls `state::follow(cx)`; then it is
  drawn again after every change of the app's state. Only what shows the playback position also calls
  `state::follow_progress(cx)`, and such a part is a small view of its own.
- A **component** without state of its own is a function returning `impl IntoElement`, or a struct with
  `#[derive(IntoElement)]` and `RenderOnce` (builder style, like `MediaCard`). State that belongs to one place on the
  screen: `window.use_keyed_state(id, cx, |window, cx| …)`.
- Everything about the app is reached through `AppState` on `cx` (`cx.player()`, `cx.settings()`, `cx.update_player(|p| …)`,
  `cx.navigate(Route::…)`); actions with messages and server calls are in `state::actions`.
- **Loading:** `state::data::*` is called while drawing and returns a `Query` (`data`, `failed()`, `is_pending()`).
  Nothing blocks: work goes through `cx.query`, `state::background` or `actions::ask`.
- Texts: `t("album.tracks")`, `t_with("album.tracks", &[("count", n.into())])` with the keys of `src/i18n/locales`.
  Dates, durations, numbers: `musify_core::i18n::format`. No new text without need; a new key goes into `de.json` and
  `en.json` and all of `extra/`, so report it instead of adding it alone.

### Sizes, colors, type

- Lengths are **design pixels**: `u(16.)` for styles (scales with the zoom), `upx(16., window)` where `Pixels` are
  needed. Never `px(…)` for a design size. Borders stay `border_1()`.
- Tailwind → here: `p-4` = `p(u(16.))` (1 step = 4 px), `text-sm` = `type_sm()` (14/20), `text-xs` `type_xs()`,
  `text-base` `type_base()`, `text-lg` `type_lg()`, `text-xl` `type_xl()`, others `type_px(size, line)`;
  `font-bold` = `bold()`, `extrabold()`, `semibold()`, `medium()`; `tracking-tight` = `tight()` (bold, extrabold and
  black only); `tracking-wide/-wider/-[0.14em]` = `wide()/wider()/widest()` (bold only); `tabular-nums` = `tabular()`;
  `rounded-md` 6 px, `rounded-lg` 8, `rounded-xl` 12, `rounded-2xl` 16, `rounded` 4. Body text is 14/21 (`text-[13px]` alone
  has line height 1.5).
- Colors only from `theme` (`theme::surface()`, `elevated()`, `highlight()`, `press()`, `divider()`, `text()`,
  `subdued()`, `muted()`, `danger()`, `warning()`, `white(alpha)`, `black(alpha)`) and `cx.accent()`: `.base` for text and
  lines, `.fill()` for areas (it can be a gradient), `.soft()`. `bg-accent` is `.bg(cx.accent().fill())`.
- `transition-colors` and the like: `transition(id, on, duration, window, cx)` gives 0…1 for blending with `mix`, or
  `Interaction` for hover/press with scaling. `cx.reduce_motion()` turns movement off.
- Widths are known, not measured: `media::page_width(&scroll, window, cx)` for pages, `shell::main_width`,
  `cx.layout().right_panel_width` … There are no media or container queries; compare with these.

### What GPUI does differently

- `div()` is a block; `.flex()` is a row, `.flex_col()` a column. Children of a flex row need `.min_w_0()` to shrink;
  truncating text needs `.truncate()` on an element with limited width. Things that must not shrink: `.flex_none()`.
- Interactive elements need an `.id(…)`, unique among siblings; in lists `("row", index)` or the item's id.
- `.hover(|s| …)`, `.group("name")` + `.group_hover("name", |s| …)`; `invisible()/visible()` for "shown on hover".
- No text shadow, blur, mask, transform, z-index, radial gradient; gradients have exactly two stops
  (`linear_gradient(angle, linear_color_stop(color, 0.), linear_color_stop(color, 1.))`, CSS angles). More stops: several
  boxes beside or above each other. What needs shapes is drawn with `canvas` and `PathBuilder`.
- Clipping is rectangular: `overflow_hidden()` with rounded corners does not round what is inside. Give images and
  backgrounds their own radius, or put `shell::rounded_corners` on top.
- Clicks: `cx.stop_propagation()` in a button's handler keeps the row around it from reacting too.
- Menus: `open_menu(Menu::new().item(…), Anchor::below(probe.bounds()) | Anchor::Point(position), window, cx)`; dialogs:
  `open_dialog(Dialog::new(title).view(entity), window, cx)`, `confirm(…)`; messages: `toast(…)`, `toast_error(…)`.
- Fields: `text_input(…)` makes the state, `TextField` (with label) or `TextInput` (bare) draws it; changes arrive through
  `cx.subscribe_in(&state, window, |this, state, event: &InputEvent, window, cx| …)`.
- Long lists: `virtual_rows` (equal heights) or `virtual_list` (known heights) inside a `scroll_area`. Pages scroll in
  their own `scroll_area`; a page is as large as the main view (`size_full` is given).
- Dragging: `on_drag(value, |value, offset, window, cx| …)`, `on_drag_move::<T>`, `on_drop::<T>`; tracks are dragged as
  `media::TrackDrag`. `DragArea` for sliders and handles.

### Same look, checked

`target/debug/musify --shots <dir> album …` (build with `--features shots`, `MUSIFY_PROFILE=dev`) draws pages of the real
app against the local test server and puts them beside the pictures of version 1 in `.dev/native/refs`.
