# Security Policy

## Authentication & Privacy

- **Delegated Official Authentication:** Dreamsborne Launcher does not handle Microsoft credentials, passwords, or OAuth tokens. It never reads Prism Launcher's `accounts.json` or token stores; Prism Launcher handles all Microsoft/Mojang authentication directly.
- **No Telemetry:** The launcher sends zero analytics or usage telemetry.

## Supply-Chain & Update Integrity

- **Signed Manifests:** Both launcher self-updates (`launcher.json`) and modpack manifests (`pack.json`) are wrapped in base64 envelopes signed with an offline **Ed25519** private key. The public verifying key is embedded at compile time.
- **Strict Hash Verification:** Every downloaded binary, mod JAR, shaderpack, config file, and resource pack is streamed through SHA-256 (and SHA-1 for resource packs) verification and exact byte-length checks before atomic persistence.
- **Origin-Scoped Credentials:** If a private pack manifest uses a bearer token, that header is only attached to requests matching the exact scheme, host, and port of the manifest origin—never forwarded to third-party download URLs (such as Modrinth).
- **Path Safety:** All manifest paths are restricted to explicit allowlisted instance subdirectories (`config/`, `shaderpacks/`, `resourcepacks/`, `dreamsborne-pack/`) and reject absolute paths, `..`, drive prefixes, symlinks, and hidden dotfiles.

## Reporting a Vulnerability

Please report security issues privately through GitHub Security Advisories on this repository rather than opening a public issue.
