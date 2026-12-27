use std::{
    fmt,
    fs::File,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, de::DeserializeOwned};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use url::Url;

pub fn https_url(raw: &str) -> Result<Url> {
    let url = Url::parse(raw).context("URL inválida")?;
    ensure!(
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none(),
        "Se requiere una URL HTTPS sin credenciales"
    );
    Ok(url)
}

/// Marks an error where the server gave no manifest at all. A manifest that arrives and fails
/// verification never carries it, so callers can tell an outage from tampering.
#[derive(Debug)]
pub struct Unreachable;

impl fmt::Display for Unreachable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("El servidor de actualizaciones no responde")
    }
}

pub fn https() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(300)))
        .build()
        .into()
}

pub fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

pub fn get_response(
    client: &ureq::Agent,
    url: &Url,
    bearer_for_origin: Option<(&Url, &str)>,
) -> Result<ureq::http::Response<ureq::Body>> {
    let mut request = client
        .get(url.as_str())
        .header("User-Agent", concat!("Dreamsborne-Launcher/", env!("CARGO_PKG_VERSION")));
    if let Some((allowed_origin, token)) = bearer_for_origin
        && same_origin(url, allowed_origin)
        && !token.trim().is_empty()
    {
        request = request.header("Authorization", &format!("Bearer {}", token.trim()));
    }
    Ok(request.call()?)
}

struct HashWriter<'a> {
    sha256: Sha256,
    sha1: Sha1,
    file: &'a mut File,
}

impl Write for HashWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.file.write(bytes)?;
        self.sha256.update(&bytes[..written]);
        self.sha1.update(&bytes[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

pub fn checked_file(
    reader: impl Read,
    directory: &Path,
    size: u64,
    expected_sha256: &str,
) -> Result<NamedTempFile> {
    checked_file_hashes(reader, directory, size, expected_sha256, None)
}

pub fn checked_file_hashes(
    reader: impl Read,
    directory: &Path,
    size: u64,
    expected_sha256: &str,
    expected_sha1: Option<&str>,
) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(directory)?;
    let mut output = HashWriter {
        sha256: Sha256::new(),
        sha1: Sha1::new(),
        file: file.as_file_mut(),
    };
    let written = io::copy(&mut reader.take(size + 1), &mut output)?;
    ensure!(written == size, "El archivo no tiene el tamaño esperado");
    ensure!(
        format!("{:x}", output.sha256.finalize()) == expected_sha256,
        "El SHA-256 no coincide"
    );
    if let Some(expected_sha1) = expected_sha1 {
        ensure!(
            format!("{:x}", output.sha1.finalize()) == expected_sha1,
            "El SHA-1 no coincide"
        );
    }
    file.as_file().sync_all()?;
    Ok(file)
}

pub fn is_hex_digest(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|byte| b"0123456789abcdef".contains(&byte))
}

pub fn validate_relative_path(raw: &str, allowed_roots: &[&str]) -> Result<PathBuf> {
    ensure!(
        !raw.is_empty()
            && raw.len() <= 240
            && !raw.starts_with('/')
            && !raw.ends_with('/')
            && !raw.contains('\\')
            && !raw.contains('\0')
            && !raw.contains(':'),
        "Ruta inválida en el manifiesto: {raw}"
    );
    let mut parts = Vec::new();
    for segment in raw.split('/') {
        ensure!(
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && !segment.starts_with('.')
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.+ ".contains(&b)),
            "Segmento de ruta inválido: {raw}"
        );
        parts.push(segment);
    }
    ensure!(parts.len() >= 2, "La ruta debe estar dentro de una subcarpeta permitida: {raw}");
    ensure!(
        allowed_roots.iter().any(|root| *root == parts[0]),
        "Carpeta destino no permitida: {}",
        parts[0]
    );
    let mut path = PathBuf::new();
    for part in parts {
        path.push(part);
    }
    ensure!(
        path.components()
            .all(|component| matches!(component, Component::Normal(_))),
        "Ruta relativa no segura: {raw}"
    );
    Ok(path)
}

pub fn download_manifest(
    client: &ureq::Agent,
    url: &Url,
    bearer: Option<&str>,
) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    const MAX: u64 = 256 * 1024;
    let bearer_origin = bearer.map(|token| (url, token));
    get_response(client, url, bearer_origin)
        .and_then(|response| {
            let reader = response.into_body().into_reader();
            Ok(reader.take(MAX + 1).read_to_end(&mut body)?)
        })
        .context(Unreachable)?;
    ensure!(body.len() as u64 <= MAX, "Manifiesto demasiado grande");
    Ok(body)
}

pub fn verify_manifest<T: DeserializeOwned>(body: &[u8], key: &VerifyingKey) -> Result<T> {
    #[derive(Deserialize)]
    struct Envelope {
        payload: String,
        signature: String,
    }
    ensure!(body.len() <= 256 * 1024, "Manifiesto demasiado grande");
    let envelope: Envelope = serde_json::from_slice(body)?;
    let payload = STANDARD.decode(envelope.payload)?;
    let signature = Signature::from_slice(&STANDARD.decode(envelope.signature)?)?;
    key.verify_strict(&payload, &signature)
        .context("Firma de manifiesto inválida")?;
    Ok(serde_json::from_slice(&payload)?)
}

pub fn release_key() -> Result<VerifyingKey> {
    let raw = option_env!("DREAMSBORNE_UPDATE_KEY")
        .filter(|value| !value.trim().is_empty())
        .context("Falta la clave pública Ed25519 de Dreamsborne")?;
    parse_verifying_key(raw)
}

pub fn parse_verifying_key(raw: &str) -> Result<VerifyingKey> {
    let bytes = STANDARD.decode(raw.trim())?;
    let bytes: [u8; 32] = bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("Clave pública Ed25519 inválida"))?;
    Ok(VerifyingKey::from_bytes(&bytes)?)
}

pub fn release_endpoint(override_url: Option<&str>, path: &str) -> Result<Option<Url>> {
    if let Some(url) = override_url.filter(|value| !value.trim().is_empty()) {
        return https_url(url).map(Some);
    }
    let Some(repo) = option_env!("DREAMSBORNE_RELEASE_REPO").filter(|v| !v.trim().is_empty())
    else {
        return Ok(None);
    };
    let valid_segment = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    ensure!(
        repo.split_once('/')
            .is_some_and(|(owner, name)| valid_segment(owner) && valid_segment(name)),
        "El repositorio de lanzamientos debe ser propietario/repositorio"
    );
    https_url(&format!("https://github.com/{repo}/releases/{path}")).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_absent_manifest_counts_as_unreachable() -> Result<()> {
        let url = https_url("https://127.0.0.1:1/pack.json")?;
        let error = download_manifest(&https(), &url, None)
            .context("outer context")
            .expect_err("nothing listens on port 1");
        assert!(error.is::<Unreachable>());

        let key = VerifyingKey::from_bytes(&[0; 32])?;
        let error = verify_manifest::<serde_json::Value>(b"<html></html>", &key)
            .expect_err("not a manifest");
        assert!(!error.is::<Unreachable>());
        Ok(())
    }

    #[test]
    fn rejects_unsafe_relative_paths() {
        let roots = &["config", "shaderpacks", "dreamsborne-pack"];
        assert!(validate_relative_path("config/dreams-shader.json", roots).is_ok());
        assert!(validate_relative_path("shaderpacks/Dreamsborne-Default.zip", roots).is_ok());
        assert!(validate_relative_path("config/../mods/evil.jar", roots).is_err());
        assert!(validate_relative_path("mods/evil.jar", roots).is_err());
        assert!(validate_relative_path("/etc/passwd", roots).is_err());
        assert!(validate_relative_path("config\\foo.json", roots).is_err());
        assert!(validate_relative_path("config/.hidden", roots).is_err());
        assert!(validate_relative_path("C:config/a.json", roots).is_err());
    }

    #[test]
    fn same_origin_guards_bearer_tokens() -> Result<()> {
        let cdn = https_url("https://cdn.dreamsborne.example/pack.json")?;
        let blob = https_url("https://cdn.dreamsborne.example/blobs/abc.jar")?;
        let modrinth = https_url("https://cdn.modrinth.com/data/abc/mod.jar")?;
        assert!(same_origin(&cdn, &blob));
        assert!(!same_origin(&cdn, &modrinth));
        Ok(())
    }
}
