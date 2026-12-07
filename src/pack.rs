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
const ALLOWED_EXTRA_ROOTS: &[&str] = &["config", "shaderpacks", "resourcepacks", "dreamsborne-pack"];
const ALLOWED_RP_ROOTS: &[&str] = &["dreamsborne-pack", "resourcepacks"];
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
            .filter(|entry| match &entry.optional {
                None => true,
                Some(meta) => settings.is_optional_enabled(&meta.id, meta.default),
            })
            .collect()
    }

    pub fn optional_mods(&self) -> Vec<(&ModEntry, &OptionalMeta)> {
        self.mods
            .iter()
            .filter_map(|entry| entry.optional.as_ref().map(|meta| (entry, meta)))
            .collect()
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
        ensure!(self.files.len() <= 500, "Demasiados archivos auxiliares en el pack");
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

        // Clean any obsolete or disabled mod JARs in the Prism instance's mods folder.
        let expected_names: HashSet<_> = active_mods
            .iter()
            .map(|entry| entry.name.to_ascii_lowercase())
            .collect();
        for entry in fs::read_dir(&mods_dir)? {
            let entry = entry?;
            let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if lower.ends_with(".jar") && !expected_names.contains(&lower) {
                let _ = fs::remove_file(entry.path());
            }
        }

        let cache = root.join("cache");
        fs::create_dir_all(&cache)?;
        let agent = https();
        let origin = manifest_url().ok().flatten();
        let token = manifest_token();
        let bearer = origin.as_ref().zip(token.as_deref());

        let total = active_mods.len() + usize::from(self.resource_pack.is_some()) + self.files.len();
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

        for extra in &self.files {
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

        cleanup_obsolete_managed(root, minecraft_dir, &new_managed)?;

        let mut marker = NamedTempFile::new_in(root)?;
        write!(marker, "{}", self.revision)?;
        marker.persist(root.join("installed-pack"))?;

        Ok(InstalledPack { resource_pack_zip })
    }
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
    let target_parent = target
        .parent()
        .context("El archivo destino no tiene carpeta padre")?;
    checked_file_hashes(File::open(&cached)?, target_parent, size, sha256, sha1)?
        .persist(target)?;
    Ok(())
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
}
