# Musify – notes for Claude

Desktop music player with a familiar three-panel streaming layout for Subsonic/OpenSubsonic (Navidrome first) and Jellyfin.
One native Rust program for Windows, drawn with GPUI; no WebView. Source-available under the Musify License
(`LICENSE`, 2.0): free private and commercial use; changing and sharing it (also changed versions) only free of charge; no selling. Dependencies must stay permissive
(MIT/Apache/BSD/ISC/Zlib, MPL-2.0 unmodified, OFL fonts); no GPL/LGPL.

## Priorities

- **Audio quality is the top priority.** f64 DSP, high-quality resampling, gapless, bit-perfect exclusive mode,
  true-peak limiting. Anything that touches the sound path needs a measurement test.
- Fast and lightweight: virtualize long lists, keep the UI thread free, never block the audio threads.
- Familiar layout, but an independent identity: follow docs/BRAND.md (no third-party names, logos, colors, fonts or copied UI texts).
- What users have (settings, logins, downloads, statistics) survives every update, also from version 1.

## Layout

- `app/` – the program: window, pages, wiring. `crates/musify-ui/` – design system (tokens, controls, menus, dialogs, lists).
- `crates/musify-core/` – servers, player state, settings, downloads, history, languages; no window.
- `crates/musify-audio/` – audio engine. `crates/musify-cast/` – network speakers. `crates/musify-platform/` – Windows
  (tray, taskbar, media keys, notifications, Discord, updater).
- `assets/` – fonts, icons, logo, texts. `packaging/windows/` – installer. `docs/ARCHITECTURE.md` – how it all works
  together and how to build UI; read it before changing pages.
- `assets/locales/<code>.json` – 27 languages, one file each. New or changed texts need every language; the tests of
  `musify_core::i18n` check keys, placeholders and plurals.
- `docs/AGENT-MODELS.md` – which model and reasoning effort to use for subagents. Follow it.

## Conventions

- Code, identifiers and comments in English. Every UI text goes through `i18n`. German UI text uses plain
  generic forms without gender characters ("Künstler", "Ersteller" — never "Künstler*innen").
- Colors only from `musify_ui::theme` and `cx.accent()`; the accent is switchable. Sizes in design pixels (`u(16.)`).
- Never log or cache URLs that contain credentials; cache keys are derived from server id + item id.
- Feature-gate OpenSubsonic features via `getOpenSubsonicExtensions`, not via the server name.
- `cargo clippy` clean; no allocation or locks in the audio callback or DSP loop.

## Commands

- `cargo run -p musify` – the app with settings of its own (`io.github.bulma1337.musify.dev`). Start release builds only
  with `MUSIFY_PROFILE=dev` set: without it they use the data of the installed Musify.
- `cargo fmt --all`, `cargo clippy --workspace --all-targets --features musify/shots -- -D warnings`, `cargo test --workspace`.
- `target/debug/musify.exe --shots <dir> <page> …` (build with `--features shots`) – pictures of pages, see `app/src/shots.rs`.
- `packaging/windows/build.ps1` – installer. `test-installer.ps1` is only for CI: it replaces the installed Musify.
- The Rust toolchain lives in `%USERPROFILE%\.cargo\bin`.

## Git

- Repo: github.com/Bulma1337/musify. One branch + PR per topic, squash-merge when green.
- Release: raise `version` in `Cargo.toml` by PR, push the tag `v<version>`; `release.yml` makes a signed draft.
  Publish only when the user asks for it.
- The updater private key lives in `%USERPROFILE%\.navify-keys\` (folder name from before the rename to Musify) and in the repo secrets – never commit it.

## Stay inside the project folder

The user runs with bypass permissions, which only cover `C:\Users\PC\Documents\Navify`. Every access outside it,
direct writes into `.git/`, **and any shell command containing `cd` / `Set-Location` / `Push-Location` or an
`$env:…=` assignment** triggers a confirmation dialog. So:

- Never change directory in a command. Use absolute paths: `git -C <path>`, `cargo … --manifest-path <path>`,
  absolute file arguments. The shell's working directory is already the project root.
- Git worktrees go to `.worktrees/<name>` (ignored), never to sibling folders.
- Local test servers live in `devservers/` (ignored; start with `devservers/start-all.ps1`, credentials in
  `devservers/test-servers.json`). Screenshots and other dev output go to `.dev/`.
- Cargo builds use the default cargo home (no env changes). To read a crate's source, use the read-only copy in
  `.dev/cargo-home/registry/src` (refresh with `cargo fetch` and `CARGO_HOME` set via the tool environment only if
  versions change), never `%USERPROFILE%\.cargo`.
- No temp files in `%TEMP%`; use `.dev/` or a crate's `target/`. Use git commands, not file edits, for anything in `.git/`.
- Subagent briefs must repeat these rules.
