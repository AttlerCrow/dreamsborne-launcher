use std::{
    env,
    fs::{self, OpenOptions, TryLockError},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, bail, ensure};

use crate::{
    bridge::DetectedLaunchers,
    channel,
    pack::Pack,
    prism::{self, PRISM_DOWNLOAD_URL},
    settings::{LauncherKind, Settings},
};

#[derive(Clone)]
pub enum Progress {
    Working(String, Option<f32>),
}

#[derive(Clone, Debug)]
pub enum LaunchOutcome {
    DirectLaunched,
    NeedsPrismAccount(PathBuf),
    OpenedLauncher(LauncherKind),
}

type Report = Arc<dyn Fn(Progress) + Send + Sync>;

const DEFAULT_MINECRAFT: &str = "26.4";
const DEFAULT_FABRIC: &str = "0.20.1";
const INSTANCE_DISPLAY_NAME: &str = channel::INSTANCE_DISPLAY_NAME;

pub fn default_server() -> String {
    setting("DREAMSBORNE_SERVER", option_env!("DREAMSBORNE_SERVER"))
        .unwrap_or_else(|| "127.0.0.1:25565".to_owned())
}

pub fn effective_server(pack: Option<&Pack>) -> String {
    pack.and_then(|p| p.server.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(default_server)
}

fn setting(name: &str, compiled: Option<&str>) -> Option<String> {
    let local = channel::allow_runtime_overrides()
        .then(|| env::var(name).ok())
        .flatten();
    local
        .or_else(|| compiled.map(str::to_owned))
        .filter(|value| !value.trim().is_empty())
}

pub fn data_dir() -> Result<PathBuf> {
    if channel::allow_runtime_overrides()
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
    .join(channel::DATA_DIR_NAME))
}

#[cfg(target_os = "macos")]
fn platform_data_dir() -> Result<PathBuf> {
    Ok(PathBuf::from(env::var_os("HOME").context("macOS no indicó HOME")?)
        .join("Library")
        .join("Application Support")
        .join(channel::DATA_DIR_NAME))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_data_dir() -> Result<PathBuf> {
    if let Some(xdg) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(xdg).join(channel::DATA_DIR_NAME_UNIX));
    }
    Ok(PathBuf::from(env::var_os("HOME").context("Linux no indicó HOME")?)
        .join(".local")
        .join("share")
        .join(channel::DATA_DIR_NAME_UNIX))
}

pub fn latest_log_path(
    root: &Path,
    settings: &Settings,
    detected: &DetectedLaunchers,
) -> Option<PathBuf> {
    let kind = detected.active_kind(settings.preferred_launcher)?;
    detected.latest_log_path(kind, root, &settings.prism_instance)
}

pub fn instance_folder(
    root: &Path,
    settings: &Settings,
    detected: &DetectedLaunchers,
) -> Option<PathBuf> {
    let kind = detected.active_kind(settings.preferred_launcher)?;
    detected.instance_dir(kind, root, &settings.prism_instance)
}

pub fn game_lock_path(
    root: &Path,
    settings: &Settings,
    detected: &DetectedLaunchers,
) -> Option<PathBuf> {
    let kind = detected.active_kind(settings.preferred_launcher)?;
    Some(
        detected
            .minecraft_dir(kind, root, &settings.prism_instance)?
            .join("dreamsborne-pack")
            .join("game.lock"),
    )
}

/// Checks whether the managed Minecraft instance currently holds the OS-kernel `game.lock`
/// acquired by `dreams-core` on startup (released automatically on normal exit or crash).
pub fn is_game_lock_held(lock_path: &Path) -> bool {
    if !lock_path.is_file() {
        return false;
    }
    let Ok(file) = OpenOptions::new().read(true).write(true).open(lock_path) else {
        return false;
    };
    match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(TryLockError::WouldBlock) => true,
        Err(TryLockError::Error(_)) => false,
    }
}

pub fn is_game_running(root: &Path, settings: &Settings, detected: &DetectedLaunchers) -> bool {
    game_lock_path(root, settings, detected).is_some_and(|path| is_game_lock_held(&path))
}

/// Synchronizes the signed pack (when configured) and updates the selected launcher's instance metadata.
pub fn sync_instance(
    root: &Path,
    settings: &Settings,
    force_repair: bool,
    report: Report,
) -> Result<(DetectedLaunchers, LauncherKind, Option<Pack>)> {
    let detected = DetectedLaunchers::detect(settings);
    let Some(kind) = detected.active_kind(settings.preferred_launcher) else {
        bail!(
            "No se encontró Prism Launcher, Minecraft Launcher ni CurseForge. Instala Prism Launcher (recomendado) en {PRISM_DOWNLOAD_URL}"
        );
    };
    let instance_id = &settings.prism_instance;
    let minecraft_dir = detected
        .minecraft_dir(kind, root, instance_id)
        .context("No se pudo resolver la carpeta de la instancia")?;

    report(Progress::Working(
        "Consultando actualizaciones del pack…".into(),
        None,
    ));
    // When a signed pack manifest URL is configured, never fall back silently to stale cached
    // mods/RP: require a verified refresh so outdated clients cannot launch into the game.
    let pack = if Pack::updates_enabled() {
        Pack::refresh(root).context(
            "No se pudo verificar la última versión de los mods/pack. Revisa tu conexión e intenta de nuevo",
        )?
    } else {
        Pack::refresh(root).or_else(|_| Pack::cached(root))?
    };

    let (mc_ver, fabric_ver, rp_zip, pack_revision, pack_sha1) = if let Some(pack) = &pack {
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
            pack.revision,
            pack.resource_pack.as_ref().map(|rp| rp.sha1.as_str()),
        )
    } else {
        let existing_rp = minecraft_dir.join("dreamsborne-pack/server-pack.zip");
        (
            DEFAULT_MINECRAFT,
            DEFAULT_FABRIC,
            existing_rp.is_file().then_some(existing_rp),
            0,
            None,
        )
    };

    crate::pack::write_client_state(
        &minecraft_dir,
        env!("CARGO_PKG_VERSION"),
        pack_revision,
        pack_sha1,
    )?;
    crate::pack::ensure_default_minecraft_options(&minecraft_dir)?;

    let server_addr = effective_server(pack.as_ref());
    validate_server_addr(&server_addr)?;
    let managed_shaderpacks = pack
        .as_ref()
        .map(Pack::managed_shaderpacks)
        .unwrap_or_default();

    report(Progress::Working(
        format!("Configurando instancia {instance_id} en {}…", kind.name()),
        Some(1.0),
    ));

    match kind {
        LauncherKind::Prism => {
            let prism = detected
                .prism
                .as_ref()
                .context("Prism Launcher no disponible")?;
            let _ = prism.ensure_instance_icon();
            prism::ensure_instance_files(
                &prism.instance_dir(instance_id),
                INSTANCE_DISPLAY_NAME,
                mc_ver,
                fabric_ver,
                settings,
                rp_zip.as_deref(),
                Some(&server_addr),
                &managed_shaderpacks,
            )?;
        }
        LauncherKind::Official => {
            let official = detected
                .official
                .as_ref()
                .context("Minecraft Launcher no disponible")?;
            official.ensure_instance_files(
                root,
                instance_id,
                INSTANCE_DISPLAY_NAME,
                mc_ver,
                fabric_ver,
                settings,
                rp_zip.as_deref(),
                Some(&server_addr),
                &managed_shaderpacks,
            )?;
        }
        LauncherKind::CurseForge => {
            let cf = detected
                .curseforge
                .as_ref()
                .context("CurseForge no disponible")?;
            cf.ensure_instance_files(
                root,
                instance_id,
                INSTANCE_DISPLAY_NAME,
                mc_ver,
                fabric_ver,
                settings,
                rp_zip.as_deref(),
                Some(&server_addr),
                &managed_shaderpacks,
            )?;
        }
    }

    Ok((detected, kind, pack))
}

/// Syncs the instance into the active launcher bridge and launches it (1-click direct in Prism,
/// or opens Minecraft Launcher / CurseForge with the synced profile ready).
pub fn play_via_bridge(
    root: &Path,
    settings: &Settings,
    report: Report,
) -> Result<(DetectedLaunchers, LaunchOutcome, Option<Pack>)> {
    let pre_detected = DetectedLaunchers::detect(settings);
    let was_existing_prism = pre_detected
        .prism
        .as_ref()
        .is_some_and(|p| p.instance_exists(&settings.prism_instance));

    let (detected, kind, pack) = sync_instance(root, settings, false, report.clone())?;
    let server = settings.auto_connect.then(|| effective_server(pack.as_ref()));
    if let Some(addr) = &server {
        validate_server_addr(addr)?;
    }

    let outcome = match kind {
        LauncherKind::Prism => {
            let prism = detected
                .prism
                .as_ref()
                .context("Prism Launcher no disponible")?;
            if !prism.has_configured_account() {
                report(Progress::Working(
                    "Abriendo Prism Launcher para iniciar sesión…".into(),
                    None,
                ));
                prism.open_prism()?;
                LaunchOutcome::NeedsPrismAccount(prism.instances_dir())
            } else {
                report(Progress::Working(
                    "Iniciando instancia en Prism Launcher…".into(),
                    None,
                ));
                prism.launch_instance(
                    &settings.prism_instance,
                    server.as_deref(),
                    !was_existing_prism,
                )?;
                LaunchOutcome::DirectLaunched
            }
        }
        LauncherKind::Official | LauncherKind::CurseForge => {
            report(Progress::Working(
                format!("Abriendo {}…", kind.name()),
                None,
            ));
            detected.open_launcher(kind)?;
            LaunchOutcome::OpenedLauncher(kind)
        }
    };

    Ok((detected, outcome, pack))
}

fn validate_server_addr(addr: &str) -> Result<()> {
    ensure!(
        !addr.is_empty()
            && addr.len() <= 255
            && addr
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-:[]".contains(&byte)),
        "Dirección de servidor inválida"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_held_game_lock_and_clears_on_release() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let lock_path = dir.path().join("game.lock");
        assert!(!is_game_lock_held(&lock_path));

        let holder = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)?;
        holder.try_lock()?;
        assert!(is_game_lock_held(&lock_path));

        drop(holder);
        assert!(!is_game_lock_held(&lock_path));
        Ok(())
    }
}
