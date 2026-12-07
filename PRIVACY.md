# Privacy Policy — Dreamsborne Launcher

*Last updated: 2026-12-06*

> **NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

**Dreamsborne Launcher** collects **zero personal data** and sends **zero telemetry**.

## 1. Data We Do Not Collect

- No analytics, usage metrics, crash reports, or advertising IDs.
- No hardware fingerprinting or background tracking.
- No Microsoft, Xbox, or Mojang credentials, passwords, email addresses, or OAuth tokens. All Minecraft authentication is handled exclusively by the external launcher you choose (Prism Launcher, the Official Minecraft Launcher, or CurseForge).

## 2. Local Files Accessed on Your Device

The launcher reads and writes only what is strictly necessary to synchronize and launch your isolated `Dreamsborne-SMP` instance:

- **Launcher data folder** (e.g., `%LOCALAPPDATA%\Dreamsborne SMP Launcher` on Windows): `settings.json`, cached signed `pack.json`, `managed-files.json`, SHA-256 download cache, and `launcher.lock`.
- **Detected launcher locations** (read-only lookup via standard folders, Windows Registry uninstall/protocol entries, and optional user-selected paths in Settings).
- **Prism Launcher `accounts.json` (read-only existence check):** inspects *only* whether the `accounts` JSON array is non-empty so the launcher can open Prism and prompt you to sign in instead of failing silently. It never reads, parses, stores, logs, or transmits tokens, profiles, usernames, or credentials.
- **Managed `Dreamsborne-SMP` instance folder:** `mods/`, `dreamsborne-pack/` (`server-pack.zip`, `client-state.json`, `game.lock`), allowed manifest subdirectories (`config/`, `shaderpacks/`, `resourcepacks/`), and launcher metadata (`mmc-pack.json`, `instance.cfg`, or the isolated `Dreamsborne SMP` entry in `launcher_profiles.json` / `minecraftinstance.json`).

Use **Settings → Uninstall Dreamsborne** at any time to remove the launcher's local data and only the Dreamsborne-managed instance(s), leaving all other Minecraft worlds, accounts, and profiles untouched.

## 3. Network Connections Made by the Launcher

When configured for distribution builds, the launcher connects **only** over HTTPS (or Minecraft Status Ping TCP) to:

1. **Launcher update endpoint** (`launcher.json` on GitHub Releases or `cdn.dreamsborne.com`) — checks for newer signed launcher versions.
2. **Modpack manifest & blob endpoints** (`pack.json` on `cdn.dreamsborne.com` and official third-party HTTPS hosts listed inside the signed manifest, such as Modrinth) — downloads verified mod JARs, configs, and the resource pack.
3. **Fabric Meta API** (`meta.fabricmc.net`, when syncing Official Minecraft Launcher or CurseForge profiles) — retrieves the official Fabric Loader version JSON.
4. **Configured Minecraft server address** (e.g., `play.dreamsborne.com:25565`) — performs a standard Minecraft Server List Ping (MOTD, player count, protocol version) to display online status.

Like any HTTPS or TCP connection, standard web/game server access logs (IP address, timestamp, requested resource, and `User-Agent: Dreamsborne-Launcher/<version>`) may be temporarily processed by Cloudflare or the hosting server strictly for content delivery, DDoS protection, and abuse prevention.

## 4. Contact

For privacy or security questions, open an advisory or contact the maintainer via [github.com/AttlerCrow/dreamsborne-launcher](https://github.com/AttlerCrow/dreamsborne-launcher).
