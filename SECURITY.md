# Security Policy

## Authentication & Privacy

- **Official Microsoft OAuth Only:** Dreamsborne Launcher authenticates users exclusively through Microsoft Entra ID OAuth 2.0 (Device Code flow) and verifies valid Minecraft: Java Edition ownership via Xbox Live and Minecraft Services.
- **No Password Handling:** The launcher never prompts for, reads, transmits, or logs Microsoft account passwords.
- **OS Keyring Storage:** OAuth refresh tokens are stored using the operating system's native secure credential manager (Windows Credential Manager, macOS Keychain, or Linux Secret Service).
- **No Telemetry:** The launcher sends zero analytics or usage telemetry.

## Supply-Chain & Update Integrity

- **Signed Manifests:** Both launcher self-updates (`launcher.json`) and modpack manifests (`pack.json`) are wrapped in base64 envelopes signed with an offline **Ed25519** private key. The public verifying key is embedded at compile time.
- **Strict Hash Verification:** Every downloaded binary, mod JAR, shaderpack, config file, and resource pack is streamed through SHA-256 (and SHA-1 for resource packs) verification and exact byte-length checks before atomic persistence.
- **Origin-Scoped Credentials:** If a private pack manifest uses a bearer token, that header is only attached to requests matching the exact scheme, host, and port of the manifest origin—never forwarded to third-party download URLs.
- **Path Safety:** All manifest paths are restricted to explicit allowlisted instance subdirectories (`config/`, `shaderpacks/`, `resourcepacks/`, `dreamsborne-pack/`) and reject absolute paths, `..`, drive prefixes, symlinks, and hidden dotfiles.

## Reporting a Vulnerability

Please report security issues privately through GitHub Security Advisories on this repository rather than opening a public issue.
