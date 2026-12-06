use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};

use anyhow::{Context, Result, bail, ensure};
use crust_core::{
    authenticator::Account,
    foundation::events::Event,
    launcher::{Launch, LaunchOptions, LoaderKind},
};

use crate::{
    account,
    pack::{InstalledPack, Pack},
    settings::Settings,
};

#[derive(Clone)]
pub enum Progress {
    Working(String, Option<f32>),
    Running,
}

type Report = Arc<dyn Fn(Progress) + Send + Sync>;

const PROFILE: &str = "Dreamsborne";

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

pub fn instance_dir(root: &Path) -> PathBuf {
    root.join("game").join("instances").join(PROFILE)
}

pub fn latest_log_path(root: &Path) -> PathBuf {
    instance_dir(root).join("logs").join("latest.log")
}

pub fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?)
}

pub fn repair_pack(root: &Path, settings: &Settings, report: Report) -> Result<Pack> {
    let (pack, _) = install_pack(root, settings, true, &report)?;
    Ok(pack)
}

pub fn play(
    root: &Path,
    account: Account,
    settings: Settings,
    report: Report,
) -> Result<(Account, Pack)> {
    let runtime = runtime()?;
    let account = account::renew(&account, &runtime)?;
    let (pack, installed) = install_pack(root, &settings, false, &report)?;
    let server = effective_server(Some(&pack));
    ensure!(
        !server.is_empty()
            && server.len() <= 255
            && server
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-:[]".contains(&byte)),
        "Dirección de servidor inválida"
    );
    run_game(
        root,
        account.clone(),
        &pack,
        &installed,
        &settings,
        Some(&server),
        runtime,
        report,
    )?;
    Ok((account, pack))
}

fn install_pack(
    root: &Path,
    settings: &Settings,
    force_repair: bool,
    report: &Report,
) -> Result<(Pack, InstalledPack)> {
    report(Progress::Working("Consultando manifiesto del pack…".into(), None));
    let pack = Pack::refresh(root)
        .or_else(|_| Pack::cached(root))?
        .context("No hay un manifiesto del pack disponible. Configura DREAMSBORNE_PACK_MANIFEST_URL o revisa tu conexión")?;
    let instance = instance_dir(root);
    let installed = pack.install(root, &instance, settings, force_repair, |index, total, name| {
        let fraction = (total > 0).then(|| index as f32 / total as f32);
        report(Progress::Working(
            format!("Sincronizando ({index}/{total}) · {name}"),
            fraction,
        ));
    })?;
    Ok((pack, installed))
}

fn launch_options(
    root: &Path,
    pack: &Pack,
    installed: &InstalledPack,
    settings: &Settings,
    server: Option<&str>,
) -> LaunchOptions {
    let mut options = LaunchOptions::new(root.join("game"), pack.minecraft.clone());
    options.instance = Some(PROFILE.to_owned());
    options.loader.kind = Some(LoaderKind::Fabric);
    options.loader.build.clone_from(&pack.fabric);
    options.loader.enable = true;
    options.memory.min = settings.jvm_min_memory();
    options.memory.max = settings.jvm_max_memory();
    options.download_concurrency = 16;
    options
        .jvm_args
        .push(format!("-Dfabric.modsFolder={}", installed.mods_dir.display()));
    if let Some(rp_zip) = &installed.resource_pack_zip {
        options
            .jvm_args
            .push(format!("-Ddreamsborne.packZip={}", rp_zip.display()));
    }
    if let Some(server) = server {
        options
            .game_args
            .extend(["--quickPlayMultiplayer".to_owned(), server.to_owned()]);
    }
    options
}

#[allow(clippy::too_many_arguments)]
fn run_game(
    root: &Path,
    account: Account,
    pack: &Pack,
    installed: &InstalledPack,
    settings: &Settings,
    server: Option<&str>,
    runtime: tokio::runtime::Runtime,
    report: Report,
) -> Result<()> {
    let options = launch_options(root, pack, installed, settings, server);
    let progress = report.clone();
    let launch = Launch::new(options, account)?.with_events(Arc::new(move |event| match event {
        Event::Check { checked, total, .. } => progress(Progress::Working(
            format!("Verificando Minecraft · {checked}/{total}"),
            (total > 0).then(|| checked as f32 / total as f32),
        )),
        Event::Progress {
            downloaded, total, ..
        } => progress(Progress::Working(
            format!(
                "Descargando Minecraft · {} / {} MB",
                downloaded / 1_000_000,
                total / 1_000_000
            ),
            (total > 0).then(|| downloaded as f32 / total as f32),
        )),
        _ => {}
    }));
    report(Progress::Working(
        "Preparando Minecraft, Java y Fabric…".into(),
        None,
    ));
    let prepared = runtime
        .block_on(launch.prepare())
        .context("No se pudo preparar Minecraft")?;
    let plan = launch.plan(&prepared)?;
    report(Progress::Working("Abriendo Minecraft…".into(), None));

    let mut cmd = Command::new(&plan.java);
    cmd.args(&plan.args)
        .current_dir(&plan.working_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    fs::create_dir_all(&plan.working_dir)?;
    let mut child = cmd.spawn().context("No se pudo iniciar Java")?;
    report(Progress::Running);
    let status = child.wait()?;
    if !status.success() {
        bail!(
            "Minecraft terminó con {status}. Revisa el último log desde Ajustes"
        );
    }
    Ok(())
}
