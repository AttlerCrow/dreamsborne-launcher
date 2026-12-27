use std::{fs, io::Write, path::Path, process::Command};

use anyhow::{Context, Error, Result, anyhow, ensure};
use ed25519_dalek::VerifyingKey;
use semver::Version;
use serde::Deserialize;
use tempfile::NamedTempFile;
use url::Url;

use crate::files::{
    checked_file, download_manifest, get_response, https, https_url, is_hex_digest,
    release_key, verify_manifest,
};
#[cfg(not(feature = "dev"))]
use crate::files::release_endpoint;

#[cfg(not(feature = "dev"))]
const MANIFEST_URL: Option<&str> = option_env!("DREAMSBORNE_UPDATE_URL");
#[cfg(feature = "dev")]
const DEV_MANIFEST_URL: Option<&str> = option_env!("DREAMSBORNE_DEV_UPDATE_URL");
const CACHE: &str = "launcher.json";
const MAX_EXE: u64 = 256 * 1024 * 1024;

#[derive(Deserialize)]
struct Manifest {
    kind: String,
    version: String,
    #[serde(default)]
    artifact: Option<Artifact>,
    #[serde(default)]
    artifacts: Vec<Artifact>,
}

#[derive(Clone, Deserialize)]
struct Artifact {
    platform: String,
    arch: String,
    url: String,
    size: u64,
    sha256: String,
}

pub struct ReadyUpdate {
    version: Version,
    executable: NamedTempFile,
}

impl ReadyUpdate {
    pub fn version(&self) -> &Version {
        &self.version
    }

    pub fn restart(self) -> Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = self.executable.as_file().metadata()?.permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(self.executable.path(), perms)?;
        }
        let current = std::env::current_exe()?;
        self_replace::self_replace(self.executable.path())?;
        Command::new(current)
            .arg("--after-update")
            .spawn()
            .context("La versión nueva quedó instalada. Vuelve a abrir el launcher")?;
        Ok(())
    }
}

pub fn enabled() -> bool {
    #[cfg(feature = "dev")]
    {
        // Keep self-update disabled on dev builds by default so public releases never overwrite a
        // local developer binary unless a dedicated dev update feed is compiled in.
        DEV_MANIFEST_URL.is_some_and(|v| !v.trim().is_empty())
    }
    #[cfg(not(feature = "dev"))]
    {
        MANIFEST_URL.is_some_and(|v| !v.trim().is_empty())
            || option_env!("DREAMSBORNE_RELEASE_REPO").is_some_and(|v| !v.trim().is_empty())
    }
}

pub fn check(root: &Path) -> Result<Option<ReadyUpdate>> {
    #[cfg(feature = "dev")]
    let manifest_url = {
        let Some(raw) = DEV_MANIFEST_URL.filter(|v| !v.trim().is_empty()) else {
            return Ok(None);
        };
        https_url(raw)?
    };
    #[cfg(not(feature = "dev"))]
    let manifest_url = release_endpoint(MANIFEST_URL, "latest/download/launcher.json")?
        .context("Falta la URL de actualizaciones del launcher")?;
    let public_key = release_key()?;
    let client = https();
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let body = download_manifest(&client, &manifest_url, None)
        .map_err(|error| unless_update_is_known(root, &public_key, &current, error))?;
    let offer = verified_offer(
        &body,
        &public_key,
        &current,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )?;
    let mut cache = NamedTempFile::new_in(root)?;
    cache.write_all(&body)?;
    cache.persist(root.join(CACHE))?;
    let Some((version, artifact, url)) = offer else {
        return Ok(None);
    };

    let body = get_response(&client, &url, None)?.into_body();
    let executable = checked_file(body.into_reader(), root, artifact.size, &artifact.sha256)?;
    Ok(Some(ReadyUpdate {
        version,
        executable,
    }))
}

/// An outage lets the player in with this launcher, but not when the last manifest the server
/// signed already required a newer one: that error stops being `Unreachable`.
fn unless_update_is_known(
    root: &Path,
    key: &VerifyingKey,
    current: &Version,
    error: Error,
) -> Error {
    let known = fs::read(root.join(CACHE)).ok().and_then(|body| {
        verified_offer(
            &body,
            key,
            current,
            std::env::consts::OS,
            std::env::consts::ARCH,
        )
        .ok()
        .flatten()
    });
    match known {
        Some((version, ..)) => {
            anyhow!(
                "Falta instalar la versión {version} del launcher, que es obligatoria: {error:#}"
            )
        }
        None => error,
    }
}

fn verified_offer(
    body: &[u8],
    key: &VerifyingKey,
    current: &Version,
    target_os: &str,
    target_arch: &str,
) -> Result<Option<(Version, Artifact, Url)>> {
    let manifest: Manifest = verify_manifest(body, key)?;
    ensure!(
        manifest.kind == "dreamsborne-launcher",
        "Tipo de manifiesto inválido"
    );
    let version = Version::parse(&manifest.version)?;
    ensure!(
        version.pre.is_empty() && version.build.is_empty(),
        "Versión de lanzamiento inválida"
    );
    if version <= *current {
        return Ok(None);
    }

    let artifact = manifest
        .artifacts
        .into_iter()
        .chain(manifest.artifact)
        .find(|item| item.platform == target_os && item.arch == target_arch)
        .with_context(|| {
            format!("No hay binario disponible para {target_os}/{target_arch} en esta versión")
        })?;

    ensure!(
        (1..=MAX_EXE).contains(&artifact.size),
        "Tamaño de actualización inválido"
    );
    ensure!(
        is_hex_digest(&artifact.sha256, 64),
        "SHA-256 de actualización inválido"
    );
    let url = https_url(&artifact.url)?;
    Ok(Some((version, artifact, url)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::json;

    #[test]
    fn an_outage_never_skips_a_known_update() -> Result<()> {
        use crate::files::Unreachable;

        let key = SigningKey::from_bytes(&[42; 32]);
        let pk = key.verifying_key();
        let root = tempfile::tempdir()?;
        let outage = || anyhow!("connection refused").context(Unreachable);
        let blocked = |current: &Version| {
            !unless_update_is_known(root.path(), &pk, current, outage()).is::<Unreachable>()
        };
        assert!(
            !blocked(&Version::new(1, 0, 0)),
            "no manifest was ever seen"
        );

        let payload = serde_json::to_vec(&json!({
            "kind": "dreamsborne-launcher",
            "version": "1.2.3",
            "artifacts": [{
                "platform": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "url": "https://example.invalid/launcher",
                "size": 1024,
                "sha256": "a".repeat(64)
            }]
        }))?;
        let store = |signature: [u8; 64]| -> Result<()> {
            let body = serde_json::to_vec(&json!({
                "payload": STANDARD.encode(&payload),
                "signature": STANDARD.encode(signature)
            }))?;
            Ok(fs::write(root.path().join(CACHE), body)?)
        };
        store(key.sign(&payload).to_bytes())?;
        assert!(blocked(&Version::new(1, 2, 2)));
        assert!(!blocked(&Version::new(1, 2, 3)));

        store([0; 64])?;
        assert!(
            !blocked(&Version::new(1, 2, 2)),
            "a forged cache is ignored"
        );
        Ok(())
    }

    #[test]
    fn only_offers_new_authentic_releases_for_matching_platform() -> Result<()> {
        let key = SigningKey::from_bytes(&[42; 32]);
        let payload = serde_json::to_vec(&json!({
            "kind": "dreamsborne-launcher",
            "version": "1.2.3",
            "artifacts": [
                {
                    "platform": "windows",
                    "arch": "x86_64",
                    "url": "https://example.invalid/Dreamsborne-Launcher-windows-x64.exe",
                    "size": 1024,
                    "sha256": "a".repeat(64)
                },
                {
                    "platform": "macos",
                    "arch": "aarch64",
                    "url": "https://example.invalid/Dreamsborne-Launcher-macos-arm64",
                    "size": 2048,
                    "sha256": "b".repeat(64)
                },
                {
                    "platform": "linux",
                    "arch": "x86_64",
                    "url": "https://example.invalid/Dreamsborne-Launcher-linux-x64",
                    "size": 3072,
                    "sha256": "c".repeat(64)
                }
            ]
        }))?;
        let signature = key.sign(&payload);
        let envelope = |bytes: &[u8]| {
            serde_json::to_vec(&json!({
                "payload": STANDARD.encode(bytes),
                "signature": STANDARD.encode(signature.to_bytes())
            }))
        };
        let release = envelope(&payload)?;
        let pk = key.verifying_key();

        let (_, win, _) = verified_offer(&release, &pk, &Version::new(1, 2, 2), "windows", "x86_64")?
            .expect("windows artifact");
        assert_eq!(win.size, 1024);

        let (_, mac, _) = verified_offer(&release, &pk, &Version::new(1, 2, 2), "macos", "aarch64")?
            .expect("macos artifact");
        assert_eq!(mac.size, 2048);

        let (_, linux, _) = verified_offer(&release, &pk, &Version::new(1, 2, 2), "linux", "x86_64")?
            .expect("linux artifact");
        assert_eq!(linux.size, 3072);

        assert!(
            verified_offer(&release, &pk, &Version::new(1, 2, 3), "windows", "x86_64")?.is_none()
        );
        let tampered = envelope(&[payload.as_slice(), b" "].concat())?;
        assert!(verified_offer(&tampered, &pk, &Version::new(1, 2, 2), "windows", "x86_64").is_err());
        Ok(())
    }
}
