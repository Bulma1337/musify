<p align="center"><img src="assets/logo/musify.svg" width="96" alt="Musify logo"></p>

<h1 align="center">Musify</h1>

<p align="center">A fast desktop music player for your own <b>Navidrome</b>, <b>Subsonic/OpenSubsonic</b> and <b>Jellyfin</b> server.</p>

<p align="center"><img src="docs/screenshots/album.png" alt="Musify playing an album, with lyrics in the side panel"></p>

## What it does

- **Light and native**: written in Rust from the window to the sound output, no browser inside. Starts in well under a second.
- **Sound first**: audio engine with 64-bit processing, hi-res up to 32 bit / 384 kHz, gapless playback, crossfade, volume normalization, true-peak limiter and an exclusive mode that plays every track at its own sample rate.
- **Equalizer**: 10 and 31 bands or parametric, presets, AutoEQ import, Deep Bass.
- **Lyrics** that scroll with the music, from your server, `.lrc` files or LRCLIB.
- **Downloads** for offline listening, playlists with drag and drop, queue, Shuffle+, continue where you stopped (also from another device).
- **Statistics**, a listening calendar, automatic playlists and a yearly Recap.
- **Your look**: 24 accent colors and gradients, miniplayer, full-screen player, 27 languages.
- **Desktop**: media keys, tray, start with Windows, Discord status.

## Screenshots

|                                              |                                           |
| :------------------------------------------: | :---------------------------------------: |
|      ![Home](docs/screenshots/home.png)      |  ![Lyrics](docs/screenshots/lyrics.png)   |
|        Home with automatic playlists         |     Lyrics that scroll with the music     |
| ![Equalizer](docs/screenshots/equalizer.png) | ![Statistics](docs/screenshots/stats.png) |
|          Equalizer with live curve           |         Your listening statistics         |

## Install

1. Download `Musify_<version>_x64-setup.exe` from [Releases](https://github.com/Bulma1337/musify/releases) and run it. No admin rights needed.
2. Start Musify and enter your server address, user name and password (or API key).

Musify updates itself. The installer is not code-signed yet, so Windows SmartScreen may ask once: "More info" → "Run anyway".

## Build it yourself

You need Windows, [Rust](https://rustup.rs) and the [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with C++ and CMake.

```bash
git clone https://github.com/Bulma1337/musify.git
cd musify
cargo run -p musify                 # run it
cargo build --release -p musify     # target/release/musify.exe
packaging/windows/build.ps1         # installer in dist-native
```

Set `MUSIFY_PROFILE=dev` to keep the settings of a test build apart from an installed Musify. Before a pull request: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`. How the code is built: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Changes to the sound path need a measurement test.

## License

Musify is free under the [Musify License](LICENSE): use it privately and commercially, change it as you like, and share the original or your changed version (for example on GitHub), but only free of charge and under the same license. Nobody may sell it, neither the original nor a changed version. A changed version has to say that it is not the official Musify. Pull requests are welcome (see section 3 of the license). Third-party components keep their own licenses.
