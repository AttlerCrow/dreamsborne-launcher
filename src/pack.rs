use std::{
    collections::{BTreeSet, HashSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use url::Url;

use crate::{
    channel,
    files::{
        checked_file_hashes, download_manifest, get_response, https, https_url, is_hex_digest,
        parse_verifying_key, release_endpoint, release_key, validate_relative_path,
        verify_manifest,
    },
    settings::Settings,
};

const PACK_URL: Option<&str> = option_env!("DREAMSBORNE_PACK_MANIFEST_URL");
const PACK_TOKEN: Option<&str> = option_env!("DREAMSBORNE_PACK_TOKEN");
const CACHE: &str = "pack.json";
const MANAGED_INDEX: &str = "managed-files.json";
const ALLOWED_EXTRA_ROOTS: &[&str] =
    &["config", "shaderpacks", "resourcepacks", "dreamsborne-pack"];
const ALLOWED_RP_ROOTS: &[&str] = &["dreamsborne-pack", "resourcepacks"];
const MAX_BACKGROUND: u64 = 16 * 1024 * 1024;
static REFRESH: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Pack {
    pub kind: String,
    #[serde(default = "default_schema")]
    pub schema: u32,
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog: Option<String>,
    pub minecraft: String,
    pub fabric: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_pack: Option<ResourcePackFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Background>,
    #[serde(default)]
    pub mods: Vec<ModEntry>,
    #[serde(default)]
    pub files: Vec<ExtraFile>,
}

const fn default_schema() -> u32 {
    2
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct OptionalMeta {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub default: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ModEntry {
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optional: Option<OptionalMeta>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ResourcePackFile {
    #[serde(default = "default_rp_target")]
    pub target: String,
    pub size: u64,
    pub sha256: String,
    pub sha1: String,
    pub url: String,
}

fn default_rp_target() -> String {
    "dreamsborne-pack/server-pack.zip".to_owned()
}

/// Play page artwork. It comes from the CDN because this repository cannot ship third-party art.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Background {
    pub size: u64,
    pub sha256: String,
    pub url: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FilePolicy {
    #[default]
    Managed,
    DefaultOnce,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ExtraFile {
    pub path: String,
    #[serde(default)]
    pub policy: FilePolicy,
    pub size: u64,
    pub sha256: String,
    pub url: String,
}

#[derive(Clone, Debug)]
pub struct InstalledPack {
    pub resource_pack_zip: Option<PathBuf>,
}

fn manifest_url() -> Result<Option<Url>> {
    let runtime_override = channel::allow_runtime_overrides()
        .then(|| std::env::var("DREAMSBORNE_PACK_MANIFEST_URL").ok())
        .flatten();
    if let Some(raw) = runtime_override.filter(|v| !v.trim().is_empty()) {
        return https_url(&raw).map(Some);
    }
    release_endpoint(PACK_URL, channel::PACK_MANIFEST_FALLBACK_PATH)
}

fn manifest_token() -> Option<String> {
    let runtime_override = channel::allow_runtime_overrides()
        .then(|| std::env::var("DREAMSBORNE_PACK_TOKEN").ok())
        .flatten();
    runtime_override
        .or_else(|| PACK_TOKEN.map(str::to_owned))
        .filter(|value| !value.trim().is_empty())
}

fn verifying_key() -> Result<ed25519_dalek::VerifyingKey> {
    if channel::allow_runtime_overrides()
        && let Ok(raw) = std::env::var("DREAMSBORNE_UPDATE_KEY")
        && !raw.trim().is_empty()
    {
        return parse_verifying_key(&raw);
    }
    release_key()
}

impl Pack {
    pub fn updates_enabled() -> bool {
        manifest_url().ok().flatten().is_some()
    }

    pub fn cached(root: &Path) -> Result<Option<Self>> {
        if let Ok(file) = File::open(root.join(CACHE)) {
            let mut bytes = Vec::new();
            file.take(256 * 1024 + 1).read_to_end(&mut bytes)?;
            return Self::signed(&bytes).map(Some);
        }
        #[cfg(any(debug_assertions, feature = "dev"))]
        if let Ok(raw) = fs::read_to_string(root.join("dev-pack.json")) {
            let pack: Self = serde_json::from_str(&raw)?;
            pack.validate()?;
            return Ok(Some(pack));
        }
        Ok(None)
    }

    /// The pack to play with during an outage: the last verified one, and only when it is already
    /// installed, so a known update is never skipped.
    pub fn installed(root: &Path) -> Option<Self> {
        Self::cached(root)
            .ok()
            .flatten()
            .filter(|pack| !pack.needs_update(root))
    }

    pub fn refresh(root: &Path) -> Result<Option<Self>> {
        let _refresh = REFRESH
            .lock()
            .map_err(|_| anyhow::anyhow!("La actualización del pack se interrumpió"))?;
        let current = Self::cached(root).ok().flatten();
        let Some(url) = manifest_url()? else {
            return Ok(current);
        };
        let token = manifest_token();
        let bytes = download_manifest(&https(), &url, token.as_deref())?;
        let candidate = Self::signed(&bytes)?;
        if let Some(existing) = &current
            && candidate.revision < existing.revision
        {
            return Ok(current);
        }
        let mut file = NamedTempFile::new_in(root)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        file.persist(root.join(CACHE))?;
        Ok(Some(candidate))
    }

    fn signed(bytes: &[u8]) -> Result<Self> {
        let pack: Self = verify_manifest(bytes, &verifying_key()?)?;
        pack.validate()?;
        Ok(pack)
    }

    pub fn active_mods(&self, settings: &Settings) -> Vec<&ModEntry> {
        self.mods
            .iter()
            .filter(|entry| {
                if settings.edition == crate::settings::PackEdition::Lite
                    && is_shader_mod(&entry.name)
                {
                    return false;
                }
                match &entry.optional {
                    None => true,
                    Some(meta) => settings.is_optional_enabled(&meta.id, meta.default),
                }
            })
            .collect()
    }

    pub fn optional_mods(&self) -> Vec<(&ModEntry, &OptionalMeta)> {
        self.mods
            .iter()
            .filter_map(|entry| entry.optional.as_ref().map(|meta| (entry, meta)))
            .collect()
    }

    /// Filenames of launcher-managed shaderpacks declared under `shaderpacks/*.zip`.
    pub fn managed_shaderpacks(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut packs = Vec::new();
        for file in &self.files {
            if file.policy != FilePolicy::Managed {
                continue;
            }
            let normalized = file.path.replace('\\', "/");
            if let Some(name) = normalized.strip_prefix("shaderpacks/")
                && !name.is_empty()
                && !name.contains('/')
                && name.to_ascii_lowercase().ends_with(".zip")
                && seen.insert(name.to_ascii_lowercase())
            {
                packs.push(name.to_owned());
            }
        }
        packs
    }

    /// Returns the verified background from the cache, downloading it first when it is missing.
    pub fn background_file(&self, root: &Path) -> Result<Option<PathBuf>> {
        let Some(background) = &self.background else {
            return Ok(None);
        };
        let cache = root.join("cache");
        fs::create_dir_all(&cache)?;
        let origin = manifest_url()?;
        let token = manifest_token();
        cached_blob(
            &https(),
            &cache,
            &background.url,
            background.size,
            &background.sha256,
            None,
            origin.as_ref().zip(token.as_deref()),
            false,
        )
        .map(Some)
    }

    pub fn needs_update(&self, root: &Path) -> bool {
        let installed = fs::read_to_string(root.join("installed-pack"))
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(0);
        self.revision > installed
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.kind == "dreamsborne-pack" && self.revision > 0 && (1..=2).contains(&self.schema),
            "Manifiesto del pack inválido"
        );
        ensure!(
            [&self.minecraft, &self.fabric].into_iter().all(|version| {
                !version.is_empty()
                    && version.len() < 32
                    && version
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
            }),
            "Versiones de Minecraft o Fabric inválidas"
        );
        if let Some(server) = &self.server {
            ensure!(
                !server.is_empty()
                    && server.len() <= 255
                    && server
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._-:[]".contains(&byte)),
                "Dirección de servidor inválida en el manifiesto"
            );
        }
        ensure!(
            !self.mods.is_empty() && self.mods.len() <= 200,
            "El manifiesto debe contener entre 1 y 200 mods"
        );
        let mut mod_names = HashSet::new();
        let mut opt_ids = HashSet::new();
        for entry in &self.mods {
            ensure!(
                entry.name.ends_with(".jar")
                    && !entry.name.starts_with('.')
                    && entry
                        .name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
                    && mod_names.insert(entry.name.to_ascii_lowercase())
                    && (1..=512 * 1024 * 1024).contains(&entry.size)
                    && is_hex_digest(&entry.sha256, 64),
                "Mod inválido en el pack: {}",
                entry.name
            );
            https_url(&entry.url)?;
            if let Some(opt) = &entry.optional {
                ensure!(
                    !opt.id.is_empty()
                        && opt.id.len() <= 48
                        && opt
                            .id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                        && !opt.label.trim().is_empty()
                        && opt_ids.insert(opt.id.to_ascii_lowercase()),
                    "Metadatos de mod opcional inválidos: {}",
                    opt.id
                );
            }
        }
        if let Some(rp) = &self.resource_pack {
            validate_relative_path(&rp.target, ALLOWED_RP_ROOTS)?;
            ensure!(
                (1..=512 * 1024 * 1024).contains(&rp.size)
                    && is_hex_digest(&rp.sha256, 64)
                    && is_hex_digest(&rp.sha1, 40),
                "Resource Pack inválido en el manifiesto"
            );
            https_url(&rp.url)?;
        }
        if let Some(background) = &self.background {
            ensure!(
                (1..=MAX_BACKGROUND).contains(&background.size)
                    && is_hex_digest(&background.sha256, 64),
                "Fondo inválido en el manifiesto"
            );
            https_url(&background.url)?;
        }
        ensure!(
            self.files.len() <= 500,
            "Demasiados archivos auxiliares en el pack"
        );
        let mut extra_paths = HashSet::new();
        for extra in &self.files {
            validate_relative_path(&extra.path, ALLOWED_EXTRA_ROOTS)?;
            ensure!(
                extra_paths.insert(extra.path.to_ascii_lowercase())
                    && (1..=512 * 1024 * 1024).contains(&extra.size)
                    && is_hex_digest(&extra.sha256, 64),
                "Archivo auxiliar inválido: {}",
                extra.path
            );
            https_url(&extra.url)?;
        }
        Ok(())
    }

    /// Synchronizes mods, managed Resource Pack, shaders, and config files directly into a Prism
    /// Launcher instance's `minecraft/` directory using the SHA-256 content-addressed cache.
    pub fn install(
        &self,
        root: &Path,
        minecraft_dir: &Path,
        settings: &Settings,
        force_repair: bool,
        progress: impl Fn(usize, usize, &str),
    ) -> Result<InstalledPack> {
        let active_mods = self.active_mods(settings);
        let mods_dir = minecraft_dir.join("mods");
        fs::create_dir_all(&mods_dir)?;
        fs::create_dir_all(minecraft_dir)?;

        let cache = root.join("cache");
        fs::create_dir_all(&cache)?;
        let agent = https();
        let origin = manifest_url().ok().flatten();
        let token = manifest_token();
        let bearer = origin.as_ref().zip(token.as_deref());

        let active_files: Vec<&ExtraFile> = self
            .files
            .iter()
            .filter(|extra| {
                !(settings.edition == crate::settings::PackEdition::Lite
                    && is_shader_file(&extra.path))
            })
            .collect();

        let total =
            active_mods.len() + usize::from(self.resource_pack.is_some()) + active_files.len();
        let mut step = 0usize;

        for entry in &active_mods {
            step += 1;
            progress(step, total, &entry.name);
            let target = mods_dir.join(&entry.name);
            sync_blob(
                &agent,
                &cache,
                &target,
                &entry.url,
                entry.size,
                &entry.sha256,
                None,
                bearer,
                force_repair,
            )
            .with_context(|| format!("No se pudo instalar el mod {}", entry.name))?;
        }

        let mut new_managed = BTreeSet::new();
        let mut resource_pack_zip = None;
        if let Some(rp) = &self.resource_pack {
            step += 1;
            progress(step, total, "Resource Pack");
            let rel = validate_relative_path(&rp.target, ALLOWED_RP_ROOTS)?;
            let target = minecraft_dir.join(&rel);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            sync_blob(
                &agent,
                &cache,
                &target,
                &rp.url,
                rp.size,
                &rp.sha256,
                Some(&rp.sha1),
                bearer,
                force_repair,
            )
            .context("No se pudo instalar el Resource Pack")?;
            // Clear any staged pending pack left by an in-game cache mirror so startup loads
            // the launcher-verified ZIP directly.
            let _ = fs::remove_file(target.with_file_name("server-pack.pending.zip"));
            new_managed.insert(rp.target.clone());
            resource_pack_zip = Some(target);
        }

        for extra in &active_files {
            step += 1;
            progress(step, total, &extra.path);
            let rel = validate_relative_path(&extra.path, ALLOWED_EXTRA_ROOTS)?;
            let target = minecraft_dir.join(&rel);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            match extra.policy {
                FilePolicy::DefaultOnce => {
                    if target.exists() {
                        continue;
                    }
                    sync_blob(
                        &agent,
                        &cache,
                        &target,
                        &extra.url,
                        extra.size,
                        &extra.sha256,
                        None,
                        bearer,
                        force_repair,
                    )
                    .with_context(|| format!("No se pudo copiar {}", extra.path))?;
                }
                FilePolicy::Managed => {
                    sync_blob(
                        &agent,
                        &cache,
                        &target,
                        &extra.url,
                        extra.size,
                        &extra.sha256,
                        None,
                        bearer,
                        force_repair,
                    )
                    .with_context(|| format!("No se pudo sincronizar {}", extra.path))?;
                    new_managed.insert(extra.path.clone());
                }
            }
        }

        // Delay cleanup until every new artifact has been verified.
        let expected_names: HashSet<_> = active_mods
            .iter()
            .map(|entry| entry.name.to_ascii_lowercase())
            .collect();
        for entry in fs::read_dir(&mods_dir)? {
            let entry = entry?;
            let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if lower.ends_with(".jar") && !expected_names.contains(&lower) {
                fs::remove_file(entry.path())
                    .with_context(|| format!("No se pudo retirar {}", entry.path().display()))?;
            }
        }

        cleanup_obsolete_managed(root, minecraft_dir, &new_managed)?;

        let mut marker = NamedTempFile::new_in(root)?;
        write!(marker, "{}", self.revision)?;
        marker.persist(root.join("installed-pack"))?;

        Ok(InstalledPack { resource_pack_zip })
    }
}

fn is_shader_mod(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("dreams-shader") || lower.starts_with("dreams_shader")
}

fn is_shader_file(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    lower.starts_with("shaderpacks/") || lower.starts_with("config/dreams-shaderpacks/")
}

/// Atomically writes `<minecraft_dir>/dreamsborne-pack/client-state.json` so `dreams-core`
/// advertises the exact launcher version and signed pack revision to the server during Configuration.
pub fn write_client_state(
    minecraft_dir: &Path,
    launcher_version: &str,
    pack_revision: u64,
    pack_sha1: Option<&str>,
) -> Result<()> {
    let dir = minecraft_dir.join("dreamsborne-pack");
    fs::create_dir_all(&dir)?;
    let state = serde_json::json!({
        "launcher_version": launcher_version,
        "pack_revision": pack_revision,
        "pack_sha1": pack_sha1.unwrap_or(""),
    });
    let bytes = serde_json::to_vec_pretty(&state)?;
    let mut tmp = NamedTempFile::new_in(&dir)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(dir.join("client-state.json"))?;
    Ok(())
}

/// Ensures `<minecraft_dir>/options.txt` sets `chunkSectionFadeInTime:0.0` (and `guiScale:2` on
/// brand-new instances where `options.txt` does not exist yet) without altering an existing
/// player's GUI scale.
pub fn ensure_default_minecraft_options(minecraft_dir: &Path) -> Result<()> {
    fs::create_dir_all(minecraft_dir)?;
    let path = minecraft_dir.join("options.txt");
    let existing = match fs::read_to_string(&path) {
        Ok(content) => Some(content),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };

    let updated = match existing.as_deref() {
        None => "chunkSectionFadeInTime:0.0\nguiScale:2\n".to_owned(),
        Some(content) => {
            let line_ending = if content.contains("\r\n") { "\r\n" } else { "\n" };
            let mut found = false;
            let mut changed = false;
            let mut lines: Vec<String> = content
                .lines()
                .map(|line| {
                    if let Some((key, val)) = line.split_once(':')
                        && key.trim() == "chunkSectionFadeInTime"
                    {
                        found = true;
                        if val.trim() != "0.0" {
                            changed = true;
                            return "chunkSectionFadeInTime:0.0".to_owned();
                        }
                    }
                    line.to_owned()
                })
                .collect();
            if !found {
                lines.push("chunkSectionFadeInTime:0.0".to_owned());
                changed = true;
            }
            if !changed {
                return Ok(());
            }
            let mut out = lines.join(line_ending);
            out.push_str(line_ending);
            out
        }
    };

    let mut tmp = NamedTempFile::new_in(minecraft_dir)?;
    tmp.write_all(updated.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn sync_blob(
    agent: &ureq::Agent,
    cache: &Path,
    target: &Path,
    raw_url: &str,
    size: u64,
    sha256: &str,
    sha1: Option<&str>,
    bearer: Option<(&Url, &str)>,
    force_repair: bool,
) -> Result<()> {
    if !force_repair && file_matches(target, size, sha256)? {
        return Ok(());
    }
    let cached = cached_blob(
        agent,
        cache,
        raw_url,
        size,
        sha256,
        sha1,
        bearer,
        force_repair,
    )?;
    let target_parent = target
        .parent()
        .context("El archivo destino no tiene carpeta padre")?;
    checked_file_hashes(File::open(&cached)?, target_parent, size, sha256, sha1)?
        .persist(target)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn cached_blob(
    agent: &ureq::Agent,
    cache: &Path,
    raw_url: &str,
    size: u64,
    sha256: &str,
    sha1: Option<&str>,
    bearer: Option<(&Url, &str)>,
    force_repair: bool,
) -> Result<PathBuf> {
    let cached = cache.join(sha256);
    if force_repair || !file_matches(&cached, size, sha256)? {
        let url = https_url(raw_url)?;
        let response = get_response(agent, &url, bearer)?;
        checked_file_hashes(
            response.into_body().into_reader(),
            cache,
            size,
            sha256,
            sha1,
        )?
        .persist(&cached)?;
    }
    Ok(cached)
}

fn file_matches(path: &Path, size: u64, sha256: &str) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() || metadata.len() != size {
        return Ok(false);
    }
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()) == sha256)
}

fn cleanup_obsolete_managed(
    root: &Path,
    minecraft_dir: &Path,
    current: &BTreeSet<String>,
) -> Result<()> {
    let index_path = root.join(MANAGED_INDEX);
    let previous: BTreeSet<String> = fs::read_to_string(&index_path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    for stale in previous.difference(current) {
        if let Ok(rel) = validate_relative_path(stale, ALLOWED_EXTRA_ROOTS) {
            let target = minecraft_dir.join(rel);
            if target.is_file() {
                let _ = fs::remove_file(target);
            }
        }
    }
    let mut tmp = NamedTempFile::new_in(root)?;
    tmp.write_all(&serde_json::to_vec_pretty(current)?)?;
    tmp.as_file().sync_all()?;
    tmp.persist(index_path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_pack() -> Pack {
        Pack {
            kind: "dreamsborne-pack".into(),
            schema: 2,
            revision: 3,
            changelog: Some("Actualización de prueba".into()),
            minecraft: "26.3".into(),
            fabric: "0.20.0".into(),
            server: Some("play.dreamsborne.example:25565".into()),
            resource_pack: Some(ResourcePackFile {
                target: "dreamsborne-pack/server-pack.zip".into(),
                size: 1024,
                sha256: "a".repeat(64),
                sha1: "b".repeat(40),
                url: "https://cdn.dreamsborne.example/blobs/rp.zip".into(),
            }),
            background: None,
            mods: vec![
                ModEntry {
                    name: "dreams-core-0.2.0.jar".into(),
                    size: 512,
                    sha256: "c".repeat(64),
                    url: "https://cdn.dreamsborne.example/blobs/core.jar".into(),
                    optional: None,
                },
                ModEntry {
                    name: "Flashback.jar".into(),
                    size: 1024,
                    sha256: "d".repeat(64),
                    url: "https://cdn.modrinth.com/data/flashback/Flashback.jar".into(),
                    optional: Some(OptionalMeta {
                        id: "flashback".into(),
                        label: "Flashback (Replays)".into(),
                        default: false,
                    }),
                },
            ],
            files: vec![
                ExtraFile {
                    path: "shaderpacks/Dreamsborne-Default.zip".into(),
                    policy: FilePolicy::Managed,
                    size: 2048,
                    sha256: "e".repeat(64),
                    url: "https://cdn.dreamsborne.example/blobs/shader.zip".into(),
                },
                ExtraFile {
                    path: "config/dreams-shader.json".into(),
                    policy: FilePolicy::DefaultOnce,
                    size: 128,
                    sha256: "f".repeat(64),
                    url: "https://cdn.dreamsborne.example/blobs/cfg.json".into(),
                },
            ],
        }
    }

    /// Exercise two signed release directories without touching a player instance.
    #[test]
    #[ignore = "requires signed pack directories and their content-addressed blobs"]
    fn upgrade_signed_release_directories() -> Result<()> {
        let previous = PathBuf::from(std::env::var("DREAMSBORNE_PREVIOUS_PACK_DIR")?);
        let staged = PathBuf::from(std::env::var("DREAMSBORNE_STAGED_PACK_DIR")?);
        let filename = if channel::IS_DEV {
            "pack-dev.json"
        } else {
            "pack.json"
        };
        let old = Pack::signed(&fs::read(previous.join(filename))?)?;
        let next = Pack::signed(&fs::read(staged.join(filename))?)?;
        assert!(next.revision > old.revision);
        let mut tampered: serde_json::Value =
            serde_json::from_slice(&fs::read(staged.join(filename))?)?;
        let signature = tampered["signature"]
            .as_str()
            .context("missing signature")?;
        let first = if signature.starts_with('A') { 'B' } else { 'A' };
        tampered["signature"] = serde_json::json!(format!(
            "{first}{}",
            signature.get(1..).context("empty signature")?
        ));
        assert!(Pack::signed(&serde_json::to_vec(&tampered)?).is_err());
        for all_optional in [false, true] {
            let temp = tempfile::tempdir()?;
            let root = temp.path();
            let mc = root.join("minecraft");
            let cache = root.join("cache");
            fs::create_dir(&cache)?;
            for (pack, source) in [(&old, &previous), (&next, &staged)] {
                let mut settings = Settings::default();
                if all_optional {
                    for (_, meta) in pack.optional_mods() {
                        settings.set_optional_enabled(&meta.id, true);
                    }
                }
                for hash in pack
                    .mods
                    .iter()
                    .map(|m| &m.sha256)
                    .chain(pack.files.iter().map(|f| &f.sha256))
                    .chain(pack.resource_pack.iter().map(|rp| &rp.sha256))
                {
                    if !cache.join(hash).exists() {
                        fs::copy(source.join("blobs").join(hash), cache.join(hash))?;
                    }
                }
                let mut preserved = Vec::new();
                for file in &pack.files {
                    if file.policy == FilePolicy::DefaultOnce {
                        let path = mc.join(&file.path);
                        fs::create_dir_all(path.parent().context("config parent")?)?;
                        fs::write(&path, b"user preference")?;
                        preserved.push(path);
                    }
                }
                assert!(pack.needs_update(root));
                let installed = pack.install(root, &mc, &settings, false, |_, _, _| {})?;
                assert!(!pack.needs_update(root));
                let mods = mc.join("mods");
                for path in preserved {
                    assert_eq!(fs::read(path)?, b"user preference");
                }
                let active = pack.active_mods(&settings);
                assert_eq!(fs::read_dir(&mods)?.count(), active.len());
                for entry in active {
                    assert!(file_matches(
                        &mods.join(&entry.name),
                        entry.size,
                        &entry.sha256
                    )?);
                }
                if let Some(rp) = &pack.resource_pack {
                    let path = installed
                        .resource_pack_zip
                        .context("missing installed pack")?;
                    assert!(file_matches(&path, rp.size, &rp.sha256)?);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn truncated_artifact_cannot_replace_an_installed_file() -> Result<()> {
        let root = tempfile::tempdir()?;
        let target = root.path().join("installed.jar");
        fs::write(&target, b"working")?;
        let hash = format!("{:x}", Sha256::digest(b"complete"));
        assert!(checked_file_hashes(&b"part"[..], root.path(), 8, &hash, None).is_err());
        assert_eq!(fs::read(&target)?, b"working");
        assert_eq!(fs::read_dir(root.path())?.count(), 1);
        checked_file_hashes(&b"complete"[..], root.path(), 8, &hash, None)?.persist(&target)?;
        assert_eq!(fs::read(&target)?, b"complete");
        Ok(())
    }

    #[test]
    fn upgrades_both_channels_from_cached_blobs_and_tracks_revision() -> Result<()> {
        for previous in [2, 30] {
            let temp = tempfile::tempdir()?;
            let root = temp.path();
            let mc = root.join("minecraft");
            let old = mc.join("mods/dreams-core-26.3.jar");
            fs::create_dir_all(mc.join("mods"))?;
            fs::create_dir_all(root.join("cache"))?;
            fs::write(&old, b"old")?;
            fs::write(root.join("installed-pack"), previous.to_string())?;

            let mut pack = sample_pack();
            pack.minecraft = "26.4".into();
            pack.fabric = "0.20.1".into();
            pack.revision = previous + 1;
            pack.resource_pack = None;
            pack.files.clear();
            let bytes = b"new client jar";
            let entry = &mut pack.mods[0];
            entry.name = "dreams-core-26.4.jar".into();
            entry.size = bytes.len() as u64;
            entry.sha256 = format!("{:x}", Sha256::digest(bytes));
            fs::write(root.join("cache").join(&entry.sha256), bytes)?;
            pack.validate()?;
            assert!(pack.needs_update(root));
            pack.install(root, &mc, &Settings::default(), false, |_, _, _| {})?;
            assert!(!old.exists());
            assert_eq!(fs::read(mc.join("mods/dreams-core-26.4.jar"))?, bytes);
            assert!(!pack.needs_update(root));
            assert!(!mc.join("mods/Flashback.jar").exists());
        }
        Ok(())
    }

    #[test]
    fn signed_recovery_restores_known_artifacts_at_higher_revision() -> Result<()> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use ed25519_dalek::{Signer, SigningKey};
        let key = SigningKey::from_bytes(&[42; 32]);
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mc = root.join("minecraft");
        fs::create_dir_all(root.join("cache"))?;
        let mut pack = sample_pack();
        pack.minecraft = "26.4".into();
        pack.fabric = "0.20.1".into();
        pack.files.clear();
        pack.resource_pack = None;
        pack.mods.truncate(1);
        let good = b"verified artifact".as_slice();
        let mut original = None;
        for (revision, bytes) in [(1, good), (2, b"regression".as_slice()), (3, good)] {
            pack.revision = revision;
            let entry = &mut pack.mods[0];
            entry.name = "dreams-core.jar".into();
            entry.size = bytes.len() as u64;
            entry.sha256 = format!("{:x}", Sha256::digest(bytes));
            let blob = root.join("cache").join(&entry.sha256);
            if revision < 3 {
                fs::write(&blob, bytes)?;
            }
            let payload = serde_json::to_vec(&pack)?;
            let envelope = serde_json::to_vec(&serde_json::json!({
                "signature": STANDARD.encode(key.sign(&payload).to_bytes()),
                "payload": STANDARD.encode(payload)
            }))?;
            let verified: Pack = verify_manifest(&envelope, &key.verifying_key())?;
            verified.validate()?;
            assert!(verified.needs_update(root));
            verified.install(root, &mc, &Settings::default(), false, |_, _, _| {})?;
            assert_eq!(fs::read(mc.join("mods/dreams-core.jar"))?, bytes);
            assert!(!verified.needs_update(root));
            if revision == 1 {
                original = Some(verified);
            }
        }
        assert!(
            !original
                .context("missing initial revision")?
                .needs_update(root)
        );
        Ok(())
    }

    #[test]
    fn validates_schema_v2_and_filters_optional_mods() -> Result<()> {
        let pack = sample_pack();
        pack.validate()?;

        let mut settings = Settings::default();
        assert_eq!(pack.active_mods(&settings).len(), 1);
        settings.set_optional_enabled("flashback", true);
        assert_eq!(pack.active_mods(&settings).len(), 2);
        Ok(())
    }

    #[test]
    fn rejects_traversal_in_extra_files() {
        let mut pack = sample_pack();
        pack.files[0].path = "config/../../evil.txt".into();
        assert!(pack.validate().is_err());
    }

    #[test]
    fn cleans_up_removed_managed_files_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mc_dir = dir.path().join("minecraft");
        let old_managed = mc_dir.join("shaderpacks/old.zip");
        let keep_managed = mc_dir.join("shaderpacks/new.zip");
        let user_file = mc_dir.join("config/options.json");
        fs::create_dir_all(old_managed.parent().unwrap())?;
        fs::create_dir_all(user_file.parent().unwrap())?;
        fs::write(&old_managed, b"old")?;
        fs::write(&keep_managed, b"new")?;
        fs::write(&user_file, b"user")?;

        let prev: BTreeSet<String> = ["shaderpacks/old.zip".into(), "shaderpacks/new.zip".into()]
            .into_iter()
            .collect();
        fs::write(dir.path().join(MANAGED_INDEX), serde_json::to_vec(&prev)?)?;

        let curr: BTreeSet<String> = ["shaderpacks/new.zip".into()].into_iter().collect();
        cleanup_obsolete_managed(dir.path(), &mc_dir, &curr)?;

        assert!(!old_managed.exists());
        assert!(keep_managed.exists());
        assert!(user_file.exists());
        Ok(())
    }

    #[test]
    fn writes_client_state_json_for_server_version_gate() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mc_dir = dir.path().join("minecraft");
        let sha1 = "0be3ac0ff89ebe989f4ea0da148700bfb910d6a0";
        write_client_state(&mc_dir, "0.2.0", 7, Some(sha1))?;
        let raw = fs::read_to_string(mc_dir.join("dreamsborne-pack/client-state.json"))?;
        let val: serde_json::Value = serde_json::from_str(&raw)?;
        assert_eq!(val["launcher_version"], "0.2.0");
        assert_eq!(val["pack_revision"], 7);
        assert_eq!(val["pack_sha1"], sha1);
        Ok(())
    }

    #[test]
    fn disables_chunk_section_fade_in_time_in_options_txt() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mc_dir = dir.path().join("minecraft");
        let options_path = mc_dir.join("options.txt");

        // Fresh instance: creates options.txt with chunkSectionFadeInTime:0.0 and guiScale:2.
        ensure_default_minecraft_options(&mc_dir)?;
        assert_eq!(
            fs::read_to_string(&options_path)?,
            "chunkSectionFadeInTime:0.0\nguiScale:2\n"
        );

        // Existing options.txt with vanilla 0.75: updates in place and preserves other settings.
        fs::write(
            &options_path,
            "version:4671\r\nchunkSectionFadeInTime:0.75\r\nrenderDistance:16\r\n",
        )?;
        ensure_default_minecraft_options(&mc_dir)?;
        assert_eq!(
            fs::read_to_string(&options_path)?,
            "version:4671\r\nchunkSectionFadeInTime:0.0\r\nrenderDistance:16\r\n"
        );

        // Existing options.txt without the key: appends chunkSectionFadeInTime:0.0.
        fs::write(&options_path, "version:4671\nrenderDistance:12\n")?;
        ensure_default_minecraft_options(&mc_dir)?;
        assert_eq!(
            fs::read_to_string(&options_path)?,
            "version:4671\nrenderDistance:12\nchunkSectionFadeInTime:0.0\n"
        );

        // Already disabled: idempotent.
        ensure_default_minecraft_options(&mc_dir)?;
        assert_eq!(
            fs::read_to_string(&options_path)?,
            "version:4671\nrenderDistance:12\nchunkSectionFadeInTime:0.0\n"
        );
        Ok(())
    }

    #[cfg(any(debug_assertions, feature = "dev"))]
    #[test]
    fn only_a_fully_installed_pack_is_playable_during_an_outage() -> Result<()> {
        let root = tempfile::tempdir()?;
        assert!(Pack::installed(root.path()).is_none());

        let pack = sample_pack();
        fs::write(
            root.path().join("dev-pack.json"),
            serde_json::to_vec(&pack)?,
        )?;
        assert!(Pack::installed(root.path()).is_none(), "never installed");
        fs::write(
            root.path().join("installed-pack"),
            (pack.revision - 1).to_string(),
        )?;
        assert!(
            Pack::installed(root.path()).is_none(),
            "known update pending"
        );
        fs::write(
            root.path().join("installed-pack"),
            pack.revision.to_string(),
        )?;
        assert_eq!(Pack::installed(root.path()), Some(pack));
        Ok(())
    }

    #[test]
    fn background_is_verified_and_served_from_cache() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut pack = sample_pack();
        assert_eq!(pack.background_file(root.path())?, None);

        let art = b"artwork";
        let sha256 = format!("{:x}", Sha256::digest(art));
        pack.background = Some(Background {
            size: art.len() as u64,
            sha256: sha256.clone(),
            url: "https://cdn.dreamsborne.example/blobs/background".into(),
        });
        pack.validate()?;
        fs::create_dir(root.path().join("cache"))?;
        let cached = root.path().join("cache").join(&sha256);
        fs::write(&cached, art)?;
        assert_eq!(pack.background_file(root.path())?, Some(cached));

        for (size, hash, url) in [
            (0, sha256.as_str(), "https://cdn.dreamsborne.example/a"),
            (MAX_BACKGROUND + 1, sha256.as_str(), "https://cdn.dreamsborne.example/a"),
            (1, "../escape", "https://cdn.dreamsborne.example/a"),
            (1, sha256.as_str(), "http://cdn.dreamsborne.example/a"),
        ] {
            pack.background = Some(Background {
                size,
                sha256: hash.into(),
                url: url.into(),
            });
            assert!(pack.validate().is_err());
        }
        Ok(())
    }

    #[test]
    fn extracts_deduplicated_managed_shaderpacks_from_files() {
        let mut pack = sample_pack();
        pack.files = vec![
            ExtraFile {
                path: "shaderpacks/Dreamsborne-Default.zip".into(),
                policy: FilePolicy::Managed,
                size: 10,
                sha256: "a".repeat(64),
                url: "https://cdn.dreamsborne.example/default.zip".into(),
            },
            ExtraFile {
                path: "shaderpacks/Dreamsborne-Dawn.zip".into(),
                policy: FilePolicy::Managed,
                size: 10,
                sha256: "b".repeat(64),
                url: "https://cdn.dreamsborne.example/dawn.zip".into(),
            },
            ExtraFile {
                path: "shaderpacks/dreamsborne-default.zip".into(),
                policy: FilePolicy::Managed,
                size: 10,
                sha256: "a".repeat(64),
                url: "https://cdn.dreamsborne.example/default.zip".into(),
            },
            ExtraFile {
                path: "shaderpacks/UserOptional.zip".into(),
                policy: FilePolicy::DefaultOnce,
                size: 10,
                sha256: "c".repeat(64),
                url: "https://cdn.dreamsborne.example/opt.zip".into(),
            },
            ExtraFile {
                path: "config/dreams-shaderpacks/managed.json".into(),
                policy: FilePolicy::Managed,
                size: 10,
                sha256: "d".repeat(64),
                url: "https://cdn.dreamsborne.example/managed.json".into(),
            },
        ];
        assert_eq!(
            pack.managed_shaderpacks(),
            vec![
                "Dreamsborne-Default.zip".to_owned(),
                "Dreamsborne-Dawn.zip".to_owned(),
            ]
        );
    }

    #[test]
    fn lite_edition_excludes_shader_mod_and_shaderpack_files() {
        let mut pack = sample_pack();
        pack.mods.push(ModEntry {
            name: "dreams-shader-0.1.0+mc26.4.jar".into(),
            size: 1024,
            sha256: "e".repeat(64),
            url: "https://cdn.dreamsborne.example/blobs/shader.jar".into(),
            optional: None,
        });

        let mut settings = Settings::default();
        assert_eq!(pack.active_mods(&settings).len(), 2);

        settings.edition = crate::settings::PackEdition::Lite;
        let lite_mods = pack.active_mods(&settings);
        assert_eq!(lite_mods.len(), 1);
        assert_eq!(lite_mods[0].name, "dreams-core-0.2.0.jar");
        assert!(is_shader_file("shaderpacks/Dreamsborne-Default.zip"));
        assert!(is_shader_file("config/dreams-shaderpacks/managed.json"));
        assert!(!is_shader_file("dreamsborne-pack/background.png"));
    }
}
