# Changelog

All notable changes to **Dreamsborne Launcher** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.3] - 2026-12-31

### Changed

- Default to Minecraft 26.4.1 for new Dev and SMP instances, the version Dreamsborne SMP runs now. Signed channel manifests continue to select the installed versions, so existing instances move with the modpack.

## [0.3.2] - 2026-12-27

### Added

- Added `2 GB` and `3 GB` RAM presets in Settings (`2, 3, 4, 6, 8, 10, 12 GB`) for 8 GB laptops with integrated graphics.

### Changed

- Lowered default RAM for brand-new installs from `6 GB` to `4 GB` (existing user settings are preserved) and lowered initial JVM heap commitment from `-Xms2G` / `2048 MB` to `-Xms512M` / `512 MB` to prevent Windows native `mmap` out-of-memory crashes (`os_windows.cpp`) on 8 GB systems.
- Allowed switching between **Dreamsborne SMP** and **Dreamsborne SMP Lite** in the sidebar even while Minecraft is open, with clear feedback explaining that the change will apply after closing and relaunching Minecraft, plus clearer tooltips on locked shader preset controls.

## [0.3.1] - 2026-12-27

### Added

- **Dreamsborne SMP Lite** selectable directly in the left sidebar alongside **Dreamsborne SMP**. Selecting Lite skips installing `dreams-shader` and `shaderpacks/` (and removes them when switching from Full), saving ~136 MB and maximizing FPS on low-end laptops while keeping the server resource pack and all core gameplay mods.

### Changed

- Low shader preset (`Dreamsborne-Default`) now also disables outlines (`dungeonsEdges`) and sun rays (`sunShafts`, `solarRays`) in addition to shadows.
- `scripts/Publish-Pack.ps1` automatically invokes `Build-ManualZip.ps1` when present in `-OutDir` so manual modpack `.zip` archives stay synchronized with published pack revisions.

### Fixed

- Fixed **Exit Code 1** (`ClassNotFoundException`) when launching through the **Official Minecraft Launcher** (or CurseForge with spaces in the instance path). Official Minecraft Launcher preserves literal `"` quotes inside `javaArgs`, which previously broke quoted `"-Ddreamsborne.packZip=..."` paths inside `Dreamsborne SMP Launcher`. The launcher now omits `-Ddreamsborne.packZip` when the resource pack is at the default `dreamsborne-pack/server-pack.zip` path (discovered natively by `dreams-core`) or contains whitespace.

## [0.3.0] - 2026-12-27

### Added

- Optional shader preset strip at the bottom of the Play page (**Vanilla**, **Low · Default** without shadows, and **High · Wild** with shadows). New instances default to shaders disabled (`Vanilla`), while existing custom shader configurations are detected and left untouched unless explicitly changed.
- Play page background delivered by the signed pack manifest (`background` in the pack spec). The launcher verifies its SHA-256, caches it, and shows it behind the whole page, so the artwork can change without a new launcher version. A local `banner.png` still takes precedence.

### Changed

- Replace the Dreamsborne wordmark with the v5 lettering.
- Reorganize the interface around one menu in the sidebar, with the server status on top. The Play button and what the launcher is doing stay in the same bottom bar on every page, optional mods move from Settings to the new Mods page, and no page cuts off its controls at the minimum window size.
- Let players in while the update server does not respond, using the last verified launcher and modpack already installed. A newer launcher or pack that was already announced stays mandatory, and an invalid signature still blocks playing.
- Give up after 20 seconds when a server accepts the connection and never answers.
- Default to Minecraft 26.4 and Fabric Loader 0.20.1 for new Dev and SMP instances. Signed channel manifests continue to select the installed versions.
- Ensure `options.txt` sets `chunkSectionFadeInTime:0.0` (and `guiScale:2` on brand-new instances) during instance sync without altering existing players' GUI scale.
- Verify all new pack files before removing obsolete mods. If a locked JAR prevents cleanup, report the failure and leave the installed revision unchanged.

## [0.2.3] - 2026-12-07

### Added
- Isolated `dev` Cargo feature (`--features dev`) with dedicated data directory (`Dreamsborne SMP Launcher Dev`), separate `launcher.lock`, separate default instance (`Dreamsborne-Dev` / Official profile `dreamsborne-dev`), `pack-dev.json` channel, runtime env overrides in release-dev builds, visible `DEV` header badge and `-dev` version label, and self-update disabled by default so public releases never overwrite a local developer binary.
- `-Channel release|dev` option in `scripts/Publish-Pack.ps1` (emitting `pack-dev.json` in `dev` while sharing content-addressed SHA-256 `blobs/`) and `scripts/Build-DevLauncher.ps1` helper script (PowerShell 5.1 & 7+ compatible).
- `AGENTS.md`, `CONTRIBUTING.md`, and `PRIVACY.md` defining Conventional Commits, SSH Ed25519-signed tags/commits, SemVer synchronization, release checklists, and zero-telemetry privacy guarantees.
- `scripts/Publish-LauncherRelease.ps1` helper for reproducible local release verification, `SHA256SUMS.txt` generation, Ed25519 `launcher.json` signing, GitHub Release publishing, and optional CDN mirror synchronization.
- Code signing & release integrity policy in `SECURITY.md` and `README.md` (including `SHA256SUMS.txt` verification steps and SignPath Foundation open-source code signing alignment).
- Hardened `.github/workflows/ci.yml` (`clippy -D warnings`) and `.github/workflows/release-launcher.yml` (`SHA256SUMS.txt`, SLSA build provenance attestations, changelog-driven release notes, updated macOS runners).

### Changed
- Replaced the 16×16 placeholder launcher icons with crisp 128×128 transparent icons for Prism Launcher, the Official Minecraft Launcher, CurseForge, and the transparent `DB SMP` badge in `assets/icons/`, with `ObjectFit::Contain` and `26px` sidebar sizing.
- Clarified `SECURITY.md` to accurately describe the non-sensitive `accounts.json` presence check added in `v0.2.2` (checks only whether the `accounts` array is non-empty; never reads or transmits credentials or tokens).

### Fixed
- Triggered a clean transient directory-change nudge inside Prism Launcher's `instances/` folder after persisting a brand-new `instance.cfg` (and before launching an unlaunched instance) so an already-running Prism Launcher window immediately indexes the new instance instead of rejecting `-l <id>` with `resolves to nothing`.

## [0.2.2] - 2026-12-06

### Added
- **Prism data folder picker (`Carpeta Prism…` / `Prism data…`)** in Settings alongside `Locate Prism…`, automatically stepping up one level if the user selects the `instances/` subfolder.
- Visible resolved `instances/` path on the Prism Launcher row in Settings.
- Pre-launch account check (`has_configured_account`) that opens Prism Launcher with a clear notice if no Microsoft account is configured yet in `accounts.json`.
- Immediate stderr/exit-code capture on Prism launch to display actionable error messages instead of timing out silently in the `Launching…` state.
- Unit tests for Qt backslash unescaping, `JvmArgs` quoting, `normalize_prism_data_dir`, `-d` flag selection, and account presence detection (`19/19` passing).

### Changed
- Marked **CurseForge** as `Experimental · Prism or Official recommended` in the bridge selector UI.
- Preserved Prism-resolved `mmc-pack.json` metadata (`org.lwjgl3`, `cachedRequires`) when `net.minecraft` and `net.fabricmc.fabric-loader` versions already match.

### Fixed
- Detected self-contained / portable Prism installations beside `prismlauncher.exe` when any of `portable.txt`, `prismlauncher.cfg`, `accounts.json`, or `instances/` exists (even before the first instance is created).
- Added `HKCU\Software\PrismLauncher` and `HKLM\Software\PrismLauncher` (`InstallDir`) to Windows registry lookup.
- Passed `-d <data_dir>` automatically whenever Prism's data directory differs from `%APPDATA%\PrismLauncher` (fixes missing instance on secondary drives).
- Unescaped Qt `QSettings::IniFormat` double backslashes (`\\` → `\`) when reading `InstanceDir` and `IconsDir` from `prismlauncher.cfg`.
- Quoted `JvmArgs` in Qt INI format to handle spaces, quotes, and commas in Windows usernames/paths safely.
- Added a 750 ms settle pause when launching a newly created instance so an already-open Prism window's `QFileSystemWatcher` indexes it before single-instance IPC `-l`.

## [0.2.1] - 2026-12-06

### Added
- Windows Registry detection for Prism Launcher (`HKCU`/`HKLM`/`WOW6432Node` `Uninstall\PrismLauncher` `InstallLocation` & `DisplayIcon`, plus `prismlauncher://` protocol handler in both English and Spanish locales, spawned with `CREATE_NO_WINDOW`).
- Automatic multi-drive scan (`C:`–`Z:`) across common install and portable directories (`PrismLauncher`, `Prism Launcher`, `Games`, `Juegos`, `Minecraft`, `Launchers`, `Programs`, `Apps`, `PortableApps`, `scoop`, `WinGet`, `Chocolatey`).
- Custom `InstanceDir` and `IconsDir` support read from `prismlauncher.cfg`.
- Manual **`Buscar Prism…` / `Locate Prism…`** native file picker in Settings to select `prismlauncher.exe` from any folder.
- Unit tests for Windows registry output parsing (Spanish/English) and portable/custom instance directory resolution (`18/18` passing).

## [0.2.0] - 2026-12-06

### Added
- Initial public release of **Dreamsborne Launcher** as a cross-platform native Rust/GPUI multi-launcher bridge and instance updater (`AGPL-3.0-or-later`).
- Multi-launcher bridge supporting **Prism Launcher** (1-click direct launch with `-l`/`-s`), **Official Minecraft Launcher** (isolated profile & Fabric Meta version JSON), and **CurseForge App** (experimental).
- Cryptographic **Ed25519** manifest verification (`pack.json` and `launcher.json`) with streaming **SHA-256** (and **SHA-1** for resource packs) integrity checks, strict path-traversal allowlisting, and origin-scoped bearer token handling.
- Mandatory pre-launch update gate preventing outdated launcher or modpack versions from joining the server, plus `dreamsborne-pack/client-state.json` and `-Ddreamsborne.launcherVersion` handshake metadata.
- Conditional top update banner (shown only when a newer launcher version or modpack revision is available, or when the check fails).
- Launching / Running play button lock backed by the OS-kernel `dreamsborne-pack/game.lock` acquired by `dreams-core`.
- `-Ddreams.shaderpacks.only=Dreamsborne-Default.zip` JVM flag for clean single-shaderpack SMP instances.
- Official embedded Win32 `DB` application icon + `VERSIONINFO` (`assets/windows/app.rc`), plus automatic instance icon sync for Prism (`icons/dreamsborne.png`) and Official Launcher (`launcher_profiles.json`).
- Dark-graphite pixel-art UI with official Dreamsborne v2 logo, live server ping, patch notes, RAM presets (`4–12 GB`), optional mod toggles, bilingual Spanish/English interface, Verify & Repair, `latest.log` shortcut, and safe two-step uninstaller.
- Minecraft Usage Guidelines (MUG) unofficial-product notice in the application UI and `README.md`.
- PowerShell 5.1 & 7+ compatibility in `scripts/New-Release.ps1` and `scripts/Publish-Pack.ps1`.
- Default local development server port aligned to standard `127.0.0.1:25565`.

[Unreleased]: https://github.com/AttlerCrow/dreamsborne-launcher/compare/v0.3.3...HEAD
[0.3.3]: https://github.com/AttlerCrow/dreamsborne-launcher/compare/v0.3.2...v0.3.3
[0.3.2]: https://github.com/AttlerCrow/dreamsborne-launcher/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/AttlerCrow/dreamsborne-launcher/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/AttlerCrow/dreamsborne-launcher/compare/v0.2.3...v0.3.0
[0.2.3]: https://github.com/AttlerCrow/dreamsborne-launcher/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/AttlerCrow/dreamsborne-launcher/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/AttlerCrow/dreamsborne-launcher/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/AttlerCrow/dreamsborne-launcher/releases/tag/v0.2.0
