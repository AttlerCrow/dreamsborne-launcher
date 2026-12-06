# Dreamsborne Launcher

> **NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

Cross-platform, native Rust/[GPUI](https://www.gpui.rs/) **instance updater and Prism Launcher bridge** for the **Dreamsborne** community (Minecraft: Java Edition).

## How It Works

Instead of duplicating Microsoft OAuth or re-downloading Minecraft itself, Dreamsborne Launcher works hand-in-hand with [Prism Launcher](https://prismlauncher.org/):

1. **Detects Prism Launcher** automatically on **Windows**, **macOS**, and **Linux** (including portable installs and Linux Flatpak).
2. **Creates & synchronizes the `Dreamsborne-SMP` instance** inside Prism (`mmc-pack.json` for Minecraft + Fabric, `instance.cfg` for RAM and resource-pack JVM property, preserving user playtime and custom Prism settings).
3. **Verifies every file cryptographically:** Fetches a signed **Ed25519** `pack.json` manifest from Dreamsborne's HTTPS server, downloads only changed deltas into a **SHA-256** content-addressed cache, updates `mods/` (including user-toggled optional mods), pre-syncs the merged **Resource Pack** (`SHA-256` + `SHA-1`), and syncs `shaderpacks/` & `config/` with `managed` vs. `default_once` policies so personal keybinds/settings are never overwritten.
4. **One-click launch:** Clicking **Play** runs `prismlauncher -l Dreamsborne-SMP -s <server>`, launching straight into the server using your legitimate Microsoft account already signed into Prism Launcher.

### Key Features

- **Zero Auth Friction & Zero Redistribution:** Prism Launcher handles official Microsoft authentication and Mojang/Fabric downloads. This public repository contains only the updater/bridge source code—zero mod JARs, zero Mojang assets, zero telemetry.
- **Private Pack Hosting + Modrinth:** Open-source third-party mods download directly from their official HTTPS URLs (e.g., Modrinth); Dreamsborne first-party content is served privately from Dreamsborne's own HTTPS host (never exposed in GitHub Releases).
- **Minimalist Twilight GPUI Interface:** Live server status ping, patch notes, RAM presets (`4–12 GB`), bilingual UI (**Español** / **English**), optional mod toggles, auto-join toggle (`-s`), one-click **Verify & Repair**, and quick `latest.log` access.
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

## License & Compliance

Licensed under **AGPL-3.0-or-later**.

**NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

This project adheres to the [Minecraft Usage Guidelines](https://www.minecraft.net/en-us/usage-guidelines): it delegates Minecraft authentication and game execution to Prism Launcher (requiring a legitimate licensed Minecraft: Java Edition account), never redistributes Mojang software or copyrighted assets, and displays the required unofficial-product notice directly inside the application UI.
