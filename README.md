# Dreamsborne Launcher

> **NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

Cross-platform, native desktop launcher for the **Dreamsborne** community (Minecraft: Java Edition), written in Rust with [GPUI](https://www.gpui.rs/).

## Overview

Dreamsborne Launcher provides a lightweight, secure, one-click way for licensed **Minecraft: Java Edition** players to launch and stay synchronized with the Dreamsborne Fabric modpack on **Windows**, **macOS**, and **Linux**.

### Key Features

- **Official Microsoft Authentication (OAuth 2.0 Device Code Flow):** Authenticates players through Microsoft Entra ID (`login.microsoftonline.com`), Xbox Live, and Minecraft Services via [`crust_core`](https://crates.io/crates/crust_core). Verifies full Minecraft: Java Edition ownership (`!demo && valid UUID`) before allowing launch.
- **OS-Native Credential Storage:** Never asks for or handles Microsoft passwords. Refresh tokens are stored exclusively in the operating system's native secret store (Windows Credential Manager, macOS Keychain, or Linux Secret Service).
- **Official Game Asset Downloads:** Never bundles or redistributes Minecraft game files, Java runtimes, or Fabric loaders. All vanilla game assets, libraries, and runtimes are fetched directly from Mojang and Fabric's official endpoints at launch time.
- **Cryptographically Signed Updates:** Launcher self-updates and modpack manifests are verified using **Ed25519** signatures and per-file **SHA-256** (plus **SHA-1** for resource packs) integrity checks before installation.
- **Private Pack Hosting & Modrinth Integration:** This public repository contains only the launcher source code and launcher binaries. Third-party open-source mods are downloaded from their original HTTPS sources (e.g., Modrinth), while Dreamsborne first-party content is hosted independently on Dreamsborne's own HTTPS server—never redistributed in Git history.
- **Player-Friendly Instance Management:**
  - Configurable JVM RAM allocation (`4 GB` – `12 GB`).
  - Bilingual interface (**English** and **Español**).
  - Live server status indicator (online players and latency).
  - Toggleable optional client mods (such as replay tools).
  - Managed vs. `default_once` config synchronization so user keybinds and video preferences are preserved across updates.
  - One-click pack integrity verification/repair and quick log access.
- **Zero Telemetry:** No analytics, tracking, or third-party telemetry SDKs.

## Security & Authentication Model

1. Authentication uses Microsoft Entra ID's public-client **Device Code flow**, opening the official Microsoft verification page in the user's system browser.
2. All remote endpoints are strictly HTTPS-only with bounded response sizes and strict path-traversal rejection.
3. Optional bearer tokens for private Dreamsborne pack endpoints are strictly scoped to the configured manifest origin and are **never** sent to third-party download hosts (such as Modrinth).
4. See [SECURITY.md](SECURITY.md) for our complete security policy.

## Building from Source

Requires Rust (2024 edition).

```powershell
# Compile-time configuration for distribution builds:
$env:DREAMSBORNE_MSA_CLIENT_ID     = "<approved-microsoft-entra-client-id>"
$env:DREAMSBORNE_RELEASE_REPO      = "AttlerCrow/dreamsborne-launcher"
$env:DREAMSBORNE_UPDATE_KEY        = "<base64-ed25519-public-key>"
$env:DREAMSBORNE_PACK_MANIFEST_URL = "https://cdn.example.com/pack.json"
$env:DREAMSBORNE_SERVER            = "play.example.com:25565"

cargo build --release --locked
```

> **Note on Microsoft Entra ID (`aka.ms/mce-reviewappid`):** Configure an Entra ID public client application supporting personal Microsoft accounts with public client flows enabled, and submit its Application (Client) ID for Minecraft: Java Edition API approval.

## Publishing Updates

### 1. Launcher Binary Releases (GitHub Releases)

Tag a new semantic version (`v0.2.0`) after bumping `Cargo.toml` and `Cargo.lock`. GitHub Actions builds signed binaries for Windows x64, macOS (Apple Silicon + Intel), and Linux x64 and publishes `launcher.json` automatically.

### 2. Modpack / Resource Pack / Config Updates (Private HTTPS CDN / VPS)

Keep your private `pack-spec.json` and Ed25519 private key **outside** this repository, then run:

```powershell
./scripts/Publish-Pack.ps1 `
  -Spec "C:\path\to\private\pack-spec.json" `
  -Key "C:\path\to\private\dreamsborne-ed25519.pem" `
  -Revision 2 `
  -BaseUrl "https://cdn.example.com/blobs" `
  -OutDir "dist/pack-r2" `
  -BuildManualZip
```

Upload only the new `blobs/<sha256>` files and then atomically replace `pack.json` on your HTTPS server (`rsync` / `scp`).

## License & Compliance

Licensed under **AGPL-3.0-or-later**.

**NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

This project adheres to the [Minecraft Usage Guidelines](https://www.minecraft.net/en-us/usage-guidelines): it requires a legitimate, licensed Microsoft account owning Minecraft: Java Edition, never redistributes Mojang software or copyrighted game assets, and displays the required unofficial-product notice directly inside the application UI.
