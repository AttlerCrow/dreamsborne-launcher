use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, ensure};

use crate::{
    pack::Pack,
    prism::{self, PrismInstallation},
    settings::Settings,
};

#[derive(Clone)]
pub enum Progress {
    Working(String, Option<f32>),
}

type Report = Arc<dyn Fn(Progress) + Send + Sync>;

const DEFAULT_MINECRAFT: &str = "26.3";
const DEFAULT_FABRIC: &str = "0.20.0";
const INSTANCE_DISPLAY_NAME: &str = "Dreamsborne SMP";

pub fn default_server() -> String {
    setting("DREAMSBORNE_SERVER", option_env!("DREAMSBORNE_SERVER"))
        .unwrap_or_else(|| "127.0.0.1:25810".to_owned())
}

pub fn effective_server(pack: Option<&Pack>) -> String {
    pack.and_then(|p| p.server.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(default_server)
}

fn setting(name: &str, compiled: Option<&str>) -> Option<String> {
    let local = cfg!(debug_assertions)
        .then(|| env::var(name).ok())
        .flatten();
    local
        .or_else(|| compiled.map(str::to_owned))
        .filter(|value| !value.trim().is_empty())
}

pub fn data_dir() -> Result<PathBuf> {
    if cfg!(debug_assertions)
        && let Some(path) = env::var_os("DREAMSBORNE_DATA_DIR")
    {
        let root = PathBuf::from(path);
        ensure!(root.is_absolute(), "La carpeta del launcher debe ser absoluta");
        fs::create_dir_all(&root)?;
        return Ok(root);
    }

    let root = platform_data_dir()?;
    ensure!(root.is_absolute(), "La carpeta del launcher debe ser absoluta");
    fs::create_dir_all(&root)?;
    Ok(root)
}

#[cfg(windows)]
fn platform_data_dir() -> Result<PathBuf> {
    Ok(PathBuf::from(
        env::var_os("LOCALAPPDATA").context("Windows no indicó LOCALAPPDATA")?,
    )
    .join("Dreamsborne SMP Launcher"))
}

#[cfg(target_os = "macos")]
fn platform_data_dir() -> Result<PathBuf> {
    Ok(PathBuf::from(env::var_os("HOME").context("macOS no indicó HOME")?)
        .join("Library")
        .join("Application Support")
        .join("Dreamsborne SMP Launcher"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_data_dir() -> Result<PathBuf> {
    if let Some(xdg) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(xdg).join("dreamsborne-smp-launcher"));
    }
    Ok(PathBuf::from(env::var_os("HOME").context("Linux no indicó HOME")?)
        .join(".local")
        .join("share")
        .join("dreamsborne-smp-launcher"))
}

pub fn latest_log_path(settings: &Settings) -> Option<PathBuf> {
    prism::detect(
        settings.prism_exe.as_deref(),
        settings.prism_data_dir.as_deref(),
    )
    .map(|p| p.latest_log_path(&settings.prism_instance))
}

pub fn instance_folder(settings: &Settings) -> Option<PathBuf> {
    prism::detect(
        settings.prism_exe.as_deref(),
        settings.prism_data_dir.as_deref(),
    )
    .map(|p| p.instance_dir(&settings.prism_instance))
}

/// Synchronizes the signed pack (when configured) and updates Prism Launcher's instance metadata.
pub fn sync_instance(
    root: &Path,
    settings: &Settings,
    force_repair: bool,
    report: Report,
) -> Result<(PrismInstallation, Option<Pack>)> {
    let prism = prism::require_prism(settings)?;
    let instance_id = &settings.prism_instance;
    let instance_dir = prism.instance_dir(instance_id);
    let minecraft_dir = prism.minecraft_dir(instance_id);

    report(Progress::Working("Consultando actualizaciones del pack…".into(), None));
    let pack = Pack::refresh(root).or_else(|_| Pack::cached(root))?;

    let (mc_ver, fabric_ver, rp_zip) = if let Some(pack) = &pack {
        let installed = pack.install(
            root,
            &minecraft_dir,
            settings,
            force_repair,
            |index, total, name| {
                let fraction = (total > 0).then(|| index as f32 / total as f32);
                report(Progress::Working(
                    format!("Sincronizando ({index}/{total}) · {name}"),
                    fraction,
                ));
            },
        )?;
        (
            pack.minecraft.as_str(),
            pack.fabric.as_str(),
            installed.resource_pack_zip,
        )
    } else {
        let existing_rp = minecraft_dir.join("dreamsborne-pack/server-pack.zip");
        (
            DEFAULT_MINECRAFT,
            DEFAULT_FABRIC,
            existing_rp.is_file().then_some(existing_rp),
        )
    };

    report(Progress::Working(
        format!("Configurando instancia {instance_id} en Prism Launcher…"),
        Some(1.0),
    ));
    prism::ensure_instance_files(
        &instance_dir,
        INSTANCE_DISPLAY_NAME,
        mc_ver,
        fabric_ver,
        settings,
        rp_zip.as_deref(),
    )?;

    Ok((prism, pack))
}

/// Syncs the Prism instance and immediately launches it (optionally joining the SMP server).
pub fn play_via_prism(
    root: &Path,
    settings: &Settings,
    report: Report,
) -> Result<Option<Pack>> {
    let (prism, pack) = sync_instance(root, settings, false, report.clone())?;
    let server = settings.auto_connect.then(|| effective_server(pack.as_ref()));
    if let Some(addr) = &server {
        ensure!(
            !addr.is_empty()
                && addr.len() <= 255
                && addr
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-:[]".contains(&byte)),
            "Dirección de servidor inválida"
        );
    }
    report(Progress::Working(
        "Iniciando instancia en Prism Launcher…".into(),
        None,
    ));
    prism.launch_instance(&settings.prism_instance, server.as_deref())?;
    Ok(pack)
}
