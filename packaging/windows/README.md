# Windows installer

`installer.nsi` (NSIS 3) builds `Musify_<version>_x64-setup.exe`. It installs for the current user, also over
version 1, and takes `/S` (silent), `/P` (progress only), `/UPDATE` (leaves shortcuts alone), `/R` (start Musify
afterwards; with `/P` or `/S`) and `/D=<folder>` (last argument, no quotes).

`build.ps1` packs `target\release\musify.exe` into `dist-native\` (after `cargo build --release -p musify`).
`test-installer.ps1` tries the result on GitHub's computers: over version 1, by hand over itself, and away
again. It refuses to run anywhere else, because it replaces an installed Musify.

## Signature and latest.json

Installed copies (1.x and 2.x) only accept a setup signed with the same key as before. Sign it with the Tauri
signer (`npx @tauri-apps/cli signer sign <setup>`, with `TAURI_SIGNING_PRIVATE_KEY` and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` from the repository secrets). The content of the written `.sig` file goes
into `latest.json` as it is; attach both the setup and `latest.json` to the release:

```json
{
  "version": "2.0.0",
  "notes": "…",
  "pub_date": "2026-01-01T00:00:00Z",
  "platforms": {
    "windows-x86_64": {
      "url": "https://github.com/Bulma1337/musify/releases/download/v2.0.0/Musify_2.0.0_x64-setup.exe",
      "signature": "<content of the .sig file>"
    }
  }
}
```
