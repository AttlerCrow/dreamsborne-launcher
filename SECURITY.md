# Security Policy

## Authentication & Privacy

- **Delegated Official Authentication:** Dreamsborne Launcher does not handle Microsoft credentials, passwords, or OAuth tokens. All Microsoft/Mojang authentication is performed directly by the user's installed launcher (Prism Launcher, Official Minecraft Launcher, or CurseForge).
- **Minimal `accounts.json` Check (Prism):** Before sending `-l <instance>` to Prism Launcher, the launcher performs a local, read-only check on whether Prism's `accounts.json` contains a non-empty `accounts` array so it can guide new users to sign in inside Prism instead of failing silently. It **never** reads, parses, stores, logs, or transmits tokens, credentials, emails, UUIDs, or usernames.
- **No Telemetry:** The launcher sends zero analytics or usage telemetry. See [PRIVACY.md](PRIVACY.md).

## Supply-Chain & Update Integrity

- **Signed Commits & Tags:** Official maintainer commits and release tags (`vX.Y.Z`) are cryptographically signed with SSH Ed25519 (`gpg.format = ssh`, fingerprint `SHA256:eRO/HCMbQjKAw7ydgJFy9qUSUvk+HiEJxt7Qeu7zetU`).
- **Signed Manifests:** Both launcher self-updates (`launcher.json`) and modpack manifests (`pack.json`) are wrapped in base64 envelopes signed with an offline **Ed25519** private key. The public verifying key is embedded at compile time. If the server does not respond, the launcher only plays with the last manifest it already verified and installed; an invalid signature always blocks playing.
- **Strict Hash Verification:** Every downloaded binary, mod JAR, shaderpack, config file, and resource pack is streamed through SHA-256 (and SHA-1 for resource packs) verification and exact byte-length checks before atomic persistence.
- **Immutable Versioned Artifacts:** Every GitHub Release and CDN mirror publishes versioned filenames (`Dreamsborne-Launcher-<version>-<platform>-<arch>`) alongside `SHA256SUMS.txt` so cached binaries never collide across releases.
- **Origin-Scoped Credentials:** If a private pack manifest uses a bearer token, that header is only attached to requests matching the exact scheme, host, and port of the manifest origin—never forwarded to third-party download URLs (such as Modrinth).
- **Path Safety:** All manifest paths are restricted to explicit allowlisted instance subdirectories (`config/`, `shaderpacks/`, `resourcepacks/`, `dreamsborne-pack/`) and reject absolute paths, `..`, drive prefixes, symlinks, and hidden dotfiles.

## Code Signing Policy

This policy documents who may build and sign distributed binaries (aligned with open-source code signing programs such as [SignPath Foundation](https://signpath.org/)):

- **Build Team & Origin:** Release binaries published under `AttlerCrow/dreamsborne-launcher` are built solely from tagged, reviewed source code in this public repository (automated via GitHub Actions on `v*.*.*` tags with SLSA build provenance attestations via `actions/attest-build-provenance`).
- **Approvers / Maintainers:** Only the repository owner (`AttlerCrow`) holds release tag-signing and manifest-signing authority.
- **Software Behavior Guarantees:** Binaries will not execute arbitrary unsigned code on launch, collect personal data without consent, include malicious functionality, or transmit user credentials.
- **Status:** While Windows Authenticode signing is pending approval, unsigned Windows releases may trigger SmartScreen or Defender ML warnings; verify `SHA256SUMS.txt` and Ed25519 signatures from official [GitHub Releases](https://github.com/AttlerCrow/dreamsborne-launcher/releases).

## Reporting a Vulnerability

Please report security issues privately through GitHub Security Advisories on this repository rather than opening a public issue.
