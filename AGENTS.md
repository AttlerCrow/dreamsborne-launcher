# Dreamsborne Launcher — Repository & Release Rules

`AttlerCrow/dreamsborne-launcher` is the **public**, open-source (`AGPL-3.0-or-later`) Rust/GPUI
instance updater and multi-launcher bridge for the Dreamsborne community (Minecraft: Java Edition).

> **NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

These rules apply to every human contributor and AI coding agent working in this repository.

## 1. Public vs. Private Boundary (Strict)

- **Never commit secrets or private keys:** Ed25519 `.pem` private keys, API tokens, bearer tokens,
  `.env` files, or credentials must always stay outside this repository.
- **Never commit proprietary content or third-party JARs:** no Minecraft/Mojang files, no mod JARs,
  no resource packs, no shaderpacks, and no private `pack-spec.json`. Modpacks and resource packs
  are hosted privately on `cdn.dreamsborne.com` / `pack.dreamsborne.com` and referenced at build time.
- **Brand hygiene:** keep `"NightFantasy"` completely out of names, strings, commits, comments, and docs.
- **No telemetry:** never add analytics, crash reporters that phone home, tracking pixels, or device fingerprinting.
- **Minecraft Usage Guidelines (MUG):**
  - Delegate all Microsoft/Mojang authentication and Minecraft downloads to the user's installed launcher
    (**Prism Launcher**, **Official Minecraft Launcher**, or **CurseForge** *(experimental)*).
  - Never request, handle, parse, log, or transmit Microsoft credentials, passwords, or OAuth tokens.
  - Keep the required unofficial-product disclaimer visible in both `README.md` and the application UI.

## 2. Commit & Branch Hygiene

- Use **[Conventional Commits](https://www.conventionalcommits.org/)** in imperative, lowercase English:
  - `feat(<scope>): ...` — user-visible capability or UI feature
  - `fix(<scope>): ...` — bug fix
  - `docs(<scope>): ...` — documentation or changelog changes
  - `refactor(<scope>): ...` — code restructuring without behavior change
  - `chore(<scope>): ...` — maintenance, dependency updates, version bumps
  - `ci(<scope>): ...` — GitHub Actions workflow changes
  - `build(<scope>): ...` — build scripts, Win32 resources, packaging
  - `security(<scope>): ...` — cryptographic verification, path safety, policy hardening
  - `test(<scope>): ...` — tests only
- Keep each commit focused on a single logical change; never bundle unrelated edits or temporary files (`dist/`, build logs, `.tmp`).
- **Signed commits & tags:** sign every commit (`git commit -S`) and every release tag (`git tag -s vX.Y.Z`)
  with the maintainer's dedicated SSH Ed25519 signing key (`gpg.format = ssh`, `commit.gpgsign = true`,
  `tag.gpgsign = true` in local git config, registered as a Signing Key on GitHub).
  If signing cannot run (e.g., headless CI without the key), report it explicitly before leaving an unsigned commit or tag.

## 3. Mandatory Pre-Commit Verification

Run all checks locally before committing or tagging any Rust change:

```powershell
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
```

- Zero warnings allowed under `-D warnings`.
- Keep `Cargo.lock` in sync and committed; always pass `--locked` in tests, clippy, and release builds.
- Keep PowerShell scripts under `scripts/` compatible with **both Windows PowerShell 5.1 and PowerShell 7+ (`pwsh`)**
  (avoid PS 7-only APIs such as `-Encoding utf8NoBOM` or `[Convert]::ToHexString`).
- Never leave `unwrap()` / `expect()` / `panic!()` on untrusted network data, manifest JSON, or user-selected file paths in non-test code.

## 4. Versioning & Detailed Changelog (`Keep a Changelog`)

- Follow **Semantic Versioning** (`MAJOR.MINOR.PATCH`).
- Every version bump **must** update all four files in the same release commit:
  1. `Cargo.toml` (`package.version`)
  2. `Cargo.lock` (`dreamsborne-launcher` entry)
  3. `assets/windows/app.rc` (`FILEVERSION`, `PRODUCTVERSION`, `FileVersion`, `ProductVersion`)
  4. `CHANGELOG.md` (move items out of `[Unreleased]` into `[X.Y.Z] - YYYY-MM-DD` with `Added`, `Changed`, `Fixed`, `Security` sections, plus comparison links at the bottom)
- Record every notable user-facing change under `[Unreleased]` in `CHANGELOG.md` as work lands.

## 5. GitHub Releases & Immutable Update Artifacts

- Every public launcher version **must** have:
  1. A **signed annotated Git tag** `vX.Y.Z` (`git tag -s vX.Y.Z -m "Release vX.Y.Z"`).
  2. A **GitHub Release** on `AttlerCrow/dreamsborne-launcher` with:
     - Versioned binary assets (e.g., `Dreamsborne-Launcher-X.Y.Z-windows-x86_64.exe` — never reuse an immutable CDN URL across versions!).
     - `SHA256SUMS.txt` covering all released binaries.
     - Ed25519-signed `launcher.json` manifest.
     - Detailed release notes extracted from `CHANGELOG.md`.
  3. Build provenance attestation (`actions/attest-build-provenance`) when built via GitHub Actions.
- **Mirror for existing clients:** when updating `cdn.dreamsborne.com/launcher.json`, always point to the **versioned** artifact filename (`Dreamsborne-Launcher-X.Y.Z-...`) to prevent Cloudflare immutable-cache SHA-256 mismatches, and purge the short link (`Dreamsborne-Launcher.exe`) only after uploading the new file.
- **Use `./scripts/Publish-LauncherRelease.ps1`** for repeatable local checks/publishing, or push the signed `vX.Y.Z` tag to trigger `.github/workflows/release-launcher.yml`.
- **Microsoft Defender false-positive submission (free):** after publishing a new Windows `.exe` while unsigned (before SignPath Foundation approval), submit the artifact at https://www.microsoft.com/en-us/wdsi/filesubmission as a software developer.

## 6. Win32 Resource Rule

- `gpui-pre-platform` already enables `gpui-pre/windows-manifest`. **Never** add `RT_MANIFEST` to
  `assets/windows/app.rc` (causes MSVC `CVT1100`); keep only `1 ICON` and `1 VERSIONINFO`.
