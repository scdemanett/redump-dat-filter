# Redump DAT Filter

[![Latest release](https://img.shields.io/github/v/release/scdemanett/redump-dat-filter?label=release)](https://github.com/scdemanett/redump-dat-filter/releases/latest)
[![CI](https://github.com/scdemanett/redump-dat-filter/actions/workflows/ci.yml/badge.svg)](https://github.com/scdemanett/redump-dat-filter/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/scdemanett/redump-dat-filter/total)](https://github.com/scdemanett/redump-dat-filter/releases)

Cross-platform Tauri desktop application for trimming Redump.org DAT collections by region and exporting an updated DAT with rewritten metadata.

## Screenshots

### Main window

![Main window with a filtered PlayStation DAT preview](docs/screenshots/redump-dat-filter-v230.webp)

### Settings

![Settings window with visible systems and default region filters](docs/screenshots/redump-dat-filter-settings-v230.webp)

## Features

- Download the latest Redump DAT for a system directly from [redump.info](https://redump.info/downloads) (no manual browser download required).
- Download the **Extras**, **Decrypted** or **BIOS** DAT for the systems that have one (cached separately). BIOS DATs don't list regions, so they are never filtered and always saved complete.
- Download cuesheets and SBI archives from the Save menu when Redump provides them.
- Batch actions for all visible systems: update every DAT with an update available, save all filtered DATs to a folder, and download all cuesheets or SBI archives.
- Live system list with disk cache and manual refresh so new Redump systems appear without an app update.
- Cheap update badges for previously downloaded DATs via HTTP HEAD checks.
- Parse large Redump DAT (XML) files entirely in the Rust backend, with download/parse progress in the UI.
- Automatically detect available regions and offer quick-select checkboxes.
- Live preview of filtered totals, renamed header/description, and suggested output filename.
- Exports a fully formatted DAT with updated `<header>` values and reduced `<game>` entries.
- Drag-and-drop local `.dat` / `.xml` files onto the window to load them.
- Built with Tauri 2 + React + TypeScript for Windows/macOS/Linux.

## Project Structure

```
src-tauri/          # Rust backend (commands, DAT parser, Redump download)
src/renderer/       # React UI
src/shared/         # Shared IPC TypeScript types + legacy parser tests
build/              # Packaging assets and icons
```

## Getting Started

Requirements:

- Node.js 22+
- Rust stable (see [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/))

```bash
npm install
npm run dev
```

The development script starts Vite for the renderer and launches the Tauri window with hot reload.

## Usage

### Download from Redump

1. In **Download from Redump**, search/select a system. Selection alone does not download.
2. For systems with more than one DAT, optionally switch from **DAT** to **Extras**, **Decrypted** or **BIOS**, then click **Download & Load** (or **Load** / **Download update** when a cached DAT exists). Progress shows checking, download percent, extract, and parse.
3. The app HEADs the Redump DAT URL when a cache exists; if the `Content-Disposition` filename is unchanged it reuses the cached file. Otherwise it downloads the DAT (unzipping it if needed) and loads it into the filter UI.
4. Use **Refresh systems** to re-scrape the Redump downloads list. Use **Check updates** / **Force refresh** as needed.

Caches live under the Tauri app data directory (not next to the binary), e.g. `%APPDATA%\com.redump.filter\cache\` on Windows:

- `redump-systems.json` — system list (refreshed in the background when older than 7 days)
- `dats/{slug}/` — cached main DAT + `meta.json`; other DATs live in `dats/{slug}/extras/`, `dats/{slug}/decrypted/` and `dats/{slug}/bios/`

On first launch after upgrading from the Electron 1.x app, an existing Electron cache under `%APPDATA%\redump-dat-filter\cache\` is copied automatically when the Tauri cache is empty.

### Batch actions for visible systems

The **All visible systems** row works on every system in your visible list (Settings), without loading each one:

- **Update All** re-downloads every DAT with an update available for the visible systems, including Extras, Decrypted and BIOS DATs you have downloaded.
- **Save All Filtered** asks for a folder once, then filters every downloaded DAT of the visible systems by your default regions and saves them there. DATs with no games in those regions are skipped and reported. BIOS DATs are saved complete.
- The arrow next to **Save All Filtered** offers **Download All Cuesheets** / **Download All SBI** for every visible system that provides them.

Existing files with the same name in the chosen folder are overwritten.

### Open a local DAT

1. Click **Open DAT** (or drag-and-drop) and choose a Redump `.dat` file.
2. Region checkboxes populate from the file. By default the app pre-selects `USA` and `World` when available.
3. Adjust selections to see an immediate preview showing updated header description, suggested filename, and matched/removed entry counts.
4. Click **Save Filtered DAT** to choose an output location.

If no entries match a selection, the preview shows an error and **Save Filtered DAT** stays disabled. Clearing all region checkboxes includes every game (`All regions`).

## Scripts

| Command             | Description                                              |
| ------------------- | -------------------------------------------------------- |
| `npm run dev`       | Start Vite + Tauri in development mode.                  |
| `npm run build`     | Build renderer assets.                                   |
| `npm run package`   | Create distributable installers via `tauri build`.       |
| `npm run test`      | Run TypeScript parser tests and Rust unit tests.         |
| `npm run clean`     | Remove `dist/` output.                                   |
| `npm run typecheck` | Run TypeScript checks without emitting files.            |
| `npm run version:check` | Verify every file carrying the app version agrees.   |
| `npm run bump -- <patch\|minor\|major\|X.Y.Z>` | Set the version in all of them at once. |

## Packaging

`npm run package` / `npm run package:signed` invokes `tauri build` for the current platform.

To release, bump with `npm run bump -- patch` (or `minor` / `major` / an explicit version) so `package.json`, `package-lock.json`, `tauri.conf.json`, `Cargo.toml` and `Cargo.lock` never drift, add a `CHANGELOG.md` entry, commit, and push a matching tag (`git tag v2.3.0 && git push origin v2.3.0`). The Release workflow first checks that the version files agree, that the tag matches them, and that the typecheck and tests pass; only then does it build. A tag with a pre-release suffix (`v2.3.0-rc.1`) becomes a GitHub pre-release, which the in-app updater skips.

CI builds all platforms and publishes a release when you push a version tag (`vX.Y.Z`). The release stays a draft until every platform has uploaded. Running the **Release** workflow from the Actions tab is a dry run: it builds everything and attaches the bundles and portable zips to the workflow run, without creating a tag or release. Each release includes:

- **Installers** (NSIS / DMG / AppImage, etc.) with signed Tauri updater artifacts and `latest.json` for in-app updates
- **Portable zips** named `redump-dat-filter-unpacked-{VERSION}-{OS}-{ARCH}.zip` (extract and run; updates open the GitHub release page)

Artifacts are published to [GitHub Releases](https://github.com/scdemanett/redump-dat-filter/releases).

macOS builds are unsigned. On first launch you may need to right-click the app and choose **Open**, or allow it in **System Settings → Privacy & Security**.

### Code signing

Windows release builds are Authenticode-signed through Azure Artifact Signing (account `scdemanett-signing`, certificate profile `scdemanett-public-trust`, named in `src-tauri/artifact-signing.json`). The overlay `src-tauri/tauri.signed.conf.json` sets `bundle.windows.signCommand` to the Windows SDK's signtool with Microsoft's Artifact Signing dlib, and Tauri runs it on the app exe, the NSIS installer and uninstaller, and the MSI, before the updater signatures are made. Tauri leaves an unsigned exe in `target/release` afterwards, so the workflow signs that one with the same command before it goes into the portable zip. The release workflow logs in with `azure/login` through OIDC (no client secret): the Entra app registration `github-artifact-signing` holds the Artifact Signing Certificate Profile Signer role on the account and a federated credential for this repository's `release` environment, which the Windows build job runs in. Its IDs are the repository variables `AZURE_TENANT_ID` and `AZURE_CLIENT_ID`; without them (forks) the overlay is skipped and builds stay unsigned. Local builds are not Authenticode-signed.

### App updates

Packaged **installed** builds check GitHub Releases on startup and can download/install updates in-app via **Download update** → **Restart and install** (signed with the Tauri updater minisign key).

**Portable zips** still check for updates, but **Download update** opens the latest GitHub release page instead of installing in-place (detected like Electron: no NSIS uninstaller / not AppImage / not under `/Applications`).

Dev builds (`npm run dev`) do not check for app updates.

**Maintainers:** generate the minisign keypair once (`npx tauri signer generate -w .tauri/redump-dat-filter.key`), embed the public key in `src-tauri/tauri.conf.json`, and set GitHub Actions secrets `TAURI_SIGNING_PRIVATE_KEY` + `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Local signed builds use [`scripts/signing-key.ps1`](scripts/signing-key.ps1) (1Password CLI via `REDUMP_DAT_FILTER_OP_PASSWORD_REF` / `OP_SERVICE_ACCOUNT_TOKEN`, or `.tauri/redump-dat-filter.key.pass`).

## Icons

Source artwork lives in `build/`:

- `icon.svg` — vector mark used in the app header
- `icon.png` — 1024×1024 master used to generate platform icons

Regenerate Tauri icons after replacing `icon.png`:

```bash
npx tauri icon build/icon.png
```

## Tech Stack

- Tauri 2 (Rust backend)
- React 19 + Vite 8
- TypeScript
- `reqwest` + `zip` for Redump download/cache
- Custom Rust DAT parser (Logiqx XML)

## License

MIT © 2026 Steven Demanett. See [LICENSE](LICENSE) and [CHANGELOG.md](CHANGELOG.md).
