# Contributing to Dreamsborne Launcher

Thank you for helping improve **Dreamsborne Launcher**! This repository is licensed under **AGPL-3.0-or-later** and strictly follows the [Minecraft Usage Guidelines](https://www.minecraft.net/en-us/usage-guidelines).

## Scope & Core Principles

- **Bridge, never a credential store:** authentication stays inside the user's installed launcher (Prism Launcher, Official Minecraft Launcher, or CurseForge). PRs that request, capture, or transmit Microsoft/Mojang tokens will be rejected.
- **Public source only:** never include mod JARs, Minecraft/Mojang assets, resource packs, shaderpacks, or private signing keys.
- **Zero telemetry:** do not introduce analytics, external trackers, or unsolicited network requests.

## Commit Style & Signed Commits

Use [Conventional Commits](https://www.conventionalcommits.org/):

```text
<type>(<scope>): <short imperative summary>
```

Common types: `feat`, `fix`, `docs`, `refactor`, `chore`, `ci`, `build`, `security`, `test`.

Examples:
- `feat(prism): add manual data folder picker in Settings`
- `fix(pack): reject symlinks when removing stale managed files`
- `docs(changelog): record v0.2.2 release notes`

Maintainer commits and release tags (`vX.Y.Z`) are **SSH Ed25519-signed** (`gpg.format = ssh`, `git commit -S`, `git tag -s`). Contributors are encouraged to sign their commits (SSH or GPG) as well.

## Development Checks

Before opening a pull request or tagging a release:

```powershell
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
```

- All unit tests must pass with `--locked`.
- Zero Clippy warnings allowed under `-D warnings`.
- Update `CHANGELOG.md` under `## [Unreleased]` for any user-visible change.
- PowerShell helper scripts under `scripts/` must remain compatible with Windows PowerShell 5.1 and PowerShell 7+.

## Release Process (Maintainers)

1. Bump the version consistently across `Cargo.toml`, `Cargo.lock`, and `assets/windows/app.rc`.
2. Move entries from `[Unreleased]` into `[X.Y.Z] - YYYY-MM-DD` in `CHANGELOG.md` and update comparison links.
3. Run `cargo test --locked` and `cargo clippy --all-targets --locked -- -D warnings`.
4. Create a signed release commit (`git commit -S -m "chore(release): prepare vX.Y.Z"`) and a signed annotated tag (`git tag -s vX.Y.Z -m "Release vX.Y.Z"`).
5. Push the branch and signed tag (`git push origin main --follow-tags`). GitHub Actions (`.github/workflows/release-launcher.yml`) builds the multi-platform binaries, generates `SHA256SUMS.txt`, signs `launcher.json` with Ed25519, emits SLSA build provenance attestations, and publishes the GitHub Release.
   - For local fallback publishing or mirroring to `cdn.dreamsborne.com`, use `./scripts/Publish-LauncherRelease.ps1`.
6. Submit any new unsigned Windows `.exe` release to [Microsoft Security Intelligence](https://www.microsoft.com/en-us/wdsi/filesubmission) to clear ML false positives until automated SignPath code signing is active.
