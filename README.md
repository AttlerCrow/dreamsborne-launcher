<p align="center">
  <img src="assets/logo.png" alt="Dreamsborne" width="460" />
</p>

<h1 align="center">Dreamsborne Launcher</h1>

<p align="center">
  Cross-platform, native Rust/<a href="https://www.gpui.rs/">GPUI</a> <strong>instance updater and multi-launcher bridge</strong> for the <strong>Dreamsborne</strong> community (Minecraft: Java Edition).
</p>

> **NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

## How It Works

Instead of duplicating Microsoft OAuth or touching another launcher's credentials, Dreamsborne Launcher synchronizes an isolated `Dreamsborne-SMP` Fabric instance into whichever supported launcher you already use:

1. **Detects installed launchers automatically** across **Windows**, **macOS**, and **Linux** (requiring at least 1):
   - **[Prism Launcher](https://prismlauncher.org/) *(Recommended)*** — 1-click direct launch (`prismlauncher -l Dreamsborne-SMP -s <server>`), portable + Flatpak aware, preserving user playtime and Prism settings.
   - **Official Minecraft Launcher** — creates an isolated `Dreamsborne SMP` Fabric profile (`launcher_profiles.json` + Fabric Meta version JSON) with its own `gameDir` so your vanilla `.minecraft` stays untouched.
   - **[CurseForge App](https://www.curseforge.com/download/app) *(Experimental)*** — creates & syncs a Fabric `Dreamsborne SMP` instance (`minecraftinstance.json` + agent registry) without disturbing your other modpacks. Prism Launcher or the Official Minecraft Launcher is recommended.
2. **Verifies every file cryptographically:** Fetches a signed **Ed25519** `pack.json` manifest from Dreamsborne's HTTPS server, downloads only changed deltas into a **SHA-256** content-addressed cache, updates `mods/` (including user-toggled optional mods), pre-syncs the merged **Resource Pack** (`SHA-256` + `SHA-1`), and syncs `shaderpacks/` & `config/` with `managed` vs. `default_once` policies.
3. **Clean built-in uninstaller:** Settings includes a two-step **Uninstall Dreamsborne** option that removes the launcher, its local cache, and only the Dreamsborne instances created across Prism, Official Minecraft Launcher, and CurseForge—leaving all other profiles, worlds, and accounts untouched.

### Key Features

- **Zero Auth Friction & Zero Redistribution:** Your chosen launcher handles official Microsoft authentication and Mojang/Fabric downloads. This public repository contains only the updater/bridge source code—zero mod JARs, zero Mojang assets, zero telemetry.
- **Private Pack Hosting + Modrinth:** Open-source third-party mods download directly from their official HTTPS URLs (e.g., Modrinth); Dreamsborne first-party content is served privately from Dreamsborne's own HTTPS host (never exposed in GitHub Releases).
- **Pixel-Art Desktop GPUI Interface:** Crisp pixel-bevel buttons and 16×16 icons, Play page background from the signed pack manifest or a user-supplied `banner.png`, live server ping, patch notes, RAM presets (`4–12 GB`), bilingual UI (**Español** / **English**), optional mod toggles, auto-join toggle (`-s`), one-click **Verify & Repair**, and quick `latest.log` access.
- **Self-Updating Native Binary:** Signed multi-platform `launcher.json` self-updates via `self-replace`.

## Building from Source

Requires Rust (2024 edition).

```powershell
# Optional compile-time configuration for distribution builds:
$env:DREAMSBORNE_RELEASE_REPO      = "AttlerCrow/dreamsborne-launcher"
$env:DREAMSBORNE_UPDATE_KEY        = "<base64-ed25519-public-key>"
$env:DREAMSBORNE_PACK_MANIFEST_URL = "https://cdn.example.com/pack.json"
$env:DREAMSBORNE_SERVER            = "play.example.com:25565"

cargo build --release --locked
```

## Publishing Pack Updates (Private HTTPS VPS / CDN)

Keep your private `pack-spec.json` and Ed25519 private key **outside** this repository, then run:

```powershell
./scripts/Publish-Pack.ps1 `
  -Spec "C:\path\to\private\pack-spec.json" `
  -Key "C:\path\to\private\dreamsborne-ed25519.pem" `
  -Revision 2 `
  -BaseUrl "https://cdn.example.com/blobs" `
  -OutDir "dist/pack-r2"
```

Upload only the new `blobs/<sha256>` files and atomically replace `pack.json` on your HTTPS server (`rsync` / `scp`).

## Releases, Integrity & Documentation

Official launcher binaries are published under [GitHub Releases](https://github.com/AttlerCrow/dreamsborne-launcher/releases) from **signed tags** (`vX.Y.Z`, SSH Ed25519) together with `SHA256SUMS.txt` and an Ed25519-signed `launcher.json`.

Verify a downloaded Windows binary in PowerShell:

```powershell
(Get-FileHash .\Dreamsborne-Launcher-0.2.2-windows-x86_64.exe -Algorithm SHA256).Hash.ToLower()
# Compare against SHA256SUMS.txt attached to the GitHub Release.
```

- [CHANGELOG.md](CHANGELOG.md) — detailed version history (Keep a Changelog)
- [SECURITY.md](SECURITY.md) — cryptographic verification, signing key fingerprint, and code signing policy
- [PRIVACY.md](PRIVACY.md) — zero-telemetry statement, local paths, and network endpoints
- [CONTRIBUTING.md](CONTRIBUTING.md) — commit rules, verification checks, and release process

## License & Compliance

Licensed under **AGPL-3.0-or-later**.

**NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

This project adheres to the [Minecraft Usage Guidelines](https://www.minecraft.net/en-us/usage-guidelines): it delegates Minecraft authentication and game execution to your chosen installed launcher (Prism Launcher, the Official Minecraft Launcher, or CurseForge — requiring a legitimate licensed Minecraft: Java Edition account), never redistributes Mojang software or copyrighted assets, collects zero telemetry, and displays the required unofficial-product notice directly inside the application UI.
