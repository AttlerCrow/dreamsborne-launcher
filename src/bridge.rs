use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use base64::Engine as _;
use serde_json::{Map, Value, json};
use tempfile::NamedTempFile;

const OFFICIAL_ICON_PNG: &[u8] = include_bytes!("../assets/icon-128.png");

use crate::{
    files::{get_response, https, https_url},
    prism::{self, PrismInstallation, format_dreamsborne_jvm_args},
    settings::{LauncherKind, Settings, is_safe_instance_id},
};

pub const OFFICIAL_PROFILE_KEY: &str = crate::channel::OFFICIAL_PROFILE_KEY;
pub const CURSEFORGE_INSTANCE_GUID: &str = "d8e4b50e-534d-5000-8000-647265616d73";
const FABRIC_PROFILE_MAX_BYTES: u64 = 512 * 1024;
#[cfg(windows)]
const OFFICIAL_STORE_AUMID: &str = "Microsoft.4297127D64EC6_8wekyb3d8bbwe!Minecraft";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OfficialExecutable {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Binary(PathBuf),
    #[cfg(windows)]
    WindowsStoreApp,
    #[cfg(target_os = "macos")]
    AppBundle(PathBuf),
    #[cfg(all(unix, not(target_os = "macos")))]
    Flatpak,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfficialInstallation {
    pub executable: OfficialExecutable,
    pub dot_minecraft: PathBuf,
}

impl OfficialInstallation {
    pub fn display_path(&self) -> String {
        match &self.executable {
            OfficialExecutable::Binary(path) => path.display().to_string(),
            #[cfg(windows)]
            OfficialExecutable::WindowsStoreApp => {
                format!("Microsoft Store ({})", self.dot_minecraft.display())
            }
            #[cfg(target_os = "macos")]
            OfficialExecutable::AppBundle(path) => path.display().to_string(),
            #[cfg(all(unix, not(target_os = "macos")))]
            OfficialExecutable::Flatpak => "flatpak (com.mojang.Minecraft)".to_owned(),
        }
    }

    pub fn instance_dir(&self, root: &Path, instance_id: &str) -> PathBuf {
        root.join("instances").join(instance_id)
    }

    pub fn minecraft_dir(&self, root: &Path, instance_id: &str) -> PathBuf {
        self.instance_dir(root, instance_id).join("minecraft")
    }

    pub fn latest_log_path(&self, root: &Path, instance_id: &str) -> PathBuf {
        self.minecraft_dir(root, instance_id)
            .join("logs")
            .join("latest.log")
    }

    pub fn instance_exists(&self, root: &Path, instance_id: &str) -> bool {
        self.minecraft_dir(root, instance_id).is_dir() && self.has_profile_entry()
    }

    fn has_profile_entry(&self) -> bool {
        profile_files(&self.dot_minecraft).into_iter().any(|path| {
            fs::read_to_string(path)
                .ok()
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                .and_then(|val| val.get("profiles")?.get(OFFICIAL_PROFILE_KEY).cloned())
                .is_some()
        })
    }

    pub fn open_launcher(&self) -> Result<()> {
        match &self.executable {
            OfficialExecutable::Binary(path) => {
                Command::new(path)
                    .spawn()
                    .context("No se pudo abrir Minecraft Launcher")?;
            }
            #[cfg(windows)]
            OfficialExecutable::WindowsStoreApp => {
                Command::new("explorer.exe")
                    .arg(format!("shell:AppsFolder\\{OFFICIAL_STORE_AUMID}"))
                    .spawn()
                    .context("No se pudo abrir Minecraft Launcher (Microsoft Store)")?;
            }
            #[cfg(target_os = "macos")]
            OfficialExecutable::AppBundle(path) => {
                Command::new("open")
                    .arg("-a")
                    .arg(path)
                    .spawn()
                    .context("No se pudo abrir Minecraft Launcher")?;
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            OfficialExecutable::Flatpak => {
                Command::new("flatpak")
                    .args(["run", "com.mojang.Minecraft"])
                    .spawn()
                    .context("No se pudo abrir Minecraft Launcher (Flatpak)")?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ensure_instance_files(
        &self,
        root: &Path,
        instance_id: &str,
        display_name: &str,
        minecraft: &str,
        fabric: &str,
        settings: &Settings,
        resource_pack_zip: Option<&Path>,
        server: Option<&str>,
        managed_shaderpacks: &[String],
    ) -> Result<()> {
        let mc_dir = self.minecraft_dir(root, instance_id);
        fs::create_dir_all(&mc_dir)?;
        fs::create_dir_all(&self.dot_minecraft)?;

        let fabric_profile = load_fabric_profile_json(root, minecraft, fabric)?;
        let version_id = fabric_profile
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("fabric-loader-{fabric}-{minecraft}"));
        ensure!(
            is_safe_version_id(&version_id),
            "ID de versión de Fabric inválido: {version_id}"
        );

        let version_dir = self.dot_minecraft.join("versions").join(&version_id);
        fs::create_dir_all(&version_dir)?;
        write_json_atomic(
            &version_dir.join(format!("{version_id}.json")),
            &fabric_profile,
        )?;

        let min_gb = (settings.memory_gb / 2).clamp(1, 2);
        let mut java_args = format!(
            "-Xmx{}G -Xms{}G -XX:+UnlockExperimentalVMOptions -XX:+UseG1GC",
            settings.memory_gb, min_gb
        );
        let pack_zip_arg = pack_zip_arg_for_java_args(&mc_dir, resource_pack_zip);
        let extra = format_dreamsborne_jvm_args(pack_zip_arg, server, managed_shaderpacks);
        if !extra.is_empty() {
            java_args.push(' ');
            java_args.push_str(&extra);
        }

        let files = profile_files_to_update(&self.dot_minecraft);
        let now = utc_now_iso8601();
        for profile_file in files {
            upsert_official_profile(
                &profile_file,
                display_name,
                &version_id,
                &mc_dir,
                &java_args,
                &now,
            )?;
        }
        Ok(())
    }

    pub fn remove_instance(&self, root: &Path, instance_id: &str) -> Result<bool> {
        ensure!(
            is_safe_instance_id(instance_id),
            "Nombre de instancia inválido"
        );
        let mut removed = false;
        for profile_file in profile_files(&self.dot_minecraft) {
            if remove_official_profile(&profile_file)? {
                removed = true;
            }
        }
        if remove_dir_safe(&self.instance_dir(root, instance_id))? {
            removed = true;
        }
        Ok(removed)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CurseForgeExecutable {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Binary(PathBuf),
    #[cfg(target_os = "macos")]
    AppBundle(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurseForgeInstallation {
    pub executable: CurseForgeExecutable,
    pub app_data_dir: PathBuf,
    pub instances_dir: PathBuf,
}

impl CurseForgeInstallation {
    pub fn display_path(&self) -> String {
        match &self.executable {
            CurseForgeExecutable::Binary(path) => path.display().to_string(),
            #[cfg(target_os = "macos")]
            CurseForgeExecutable::AppBundle(path) => path.display().to_string(),
        }
    }

    pub fn instance_dir(&self, instance_id: &str) -> PathBuf {
        self.instances_dir.join(instance_id)
    }

    pub fn minecraft_dir(&self, instance_id: &str) -> PathBuf {
        // CurseForge stores mods/, config/, logs/, etc. directly in the instance folder.
        self.instance_dir(instance_id)
    }

    pub fn latest_log_path(&self, instance_id: &str) -> PathBuf {
        self.minecraft_dir(instance_id)
            .join("logs")
            .join("latest.log")
    }

    pub fn instance_exists(&self, instance_id: &str) -> bool {
        self.instance_dir(instance_id)
            .join("minecraftinstance.json")
            .is_file()
    }

    pub fn open_launcher(&self) -> Result<()> {
        match &self.executable {
            CurseForgeExecutable::Binary(path) => {
                Command::new(path)
                    .spawn()
                    .context("No se pudo abrir CurseForge")?;
            }
            #[cfg(target_os = "macos")]
            CurseForgeExecutable::AppBundle(path) => {
                Command::new("open")
                    .arg("-a")
                    .arg(path)
                    .spawn()
                    .context("No se pudo abrir CurseForge")?;
            }
        }
        Ok(())
    }

    fn registry_file(&self) -> PathBuf {
        self.app_data_dir
            .join("agent")
            .join("GameInstances")
            .join("MinecraftGameInstance.json")
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ensure_instance_files(
        &self,
        root: &Path,
        instance_id: &str,
        display_name: &str,
        minecraft: &str,
        fabric: &str,
        settings: &Settings,
        resource_pack_zip: Option<&Path>,
        server: Option<&str>,
        managed_shaderpacks: &[String],
    ) -> Result<()> {
        let inst_dir = self.instance_dir(instance_id);
        fs::create_dir_all(&inst_dir)?;
        fs::create_dir_all(inst_dir.join("mods"))?;

        let fabric_profile = load_fabric_profile_json(root, minecraft, fabric)?;
        let version_json_str = serde_json::to_string(&fabric_profile)?;

        let existing = read_json_object(&inst_dir.join("minecraftinstance.json")).ok();
        let entry = build_curseforge_instance_entry(
            existing.as_ref(),
            &inst_dir,
            display_name,
            minecraft,
            fabric,
            &version_json_str,
            settings,
            resource_pack_zip,
            server,
            managed_shaderpacks,
        );

        write_json_atomic(&inst_dir.join("minecraftinstance.json"), &entry)?;

        let registry = self.registry_file();
        if let Some(parent) = registry.parent() {
            fs::create_dir_all(parent)?;
        }
        upsert_curseforge_registry(&registry, &entry)?;
        Ok(())
    }

    pub fn remove_instance(&self, instance_id: &str) -> Result<bool> {
        ensure!(
            is_safe_instance_id(instance_id),
            "Nombre de instancia inválido"
        );
        let inst_dir = self.instance_dir(instance_id);
        let mut removed = false;
        let registry = self.registry_file();
        if registry.is_file() && remove_from_curseforge_registry(&registry, &inst_dir)? {
            removed = true;
        }
        if remove_dir_safe(&inst_dir)? {
            removed = true;
        }
        Ok(removed)
    }
}

#[derive(Clone, Debug, Default)]
pub struct DetectedLaunchers {
    pub prism: Option<PrismInstallation>,
    pub official: Option<OfficialInstallation>,
    pub curseforge: Option<CurseForgeInstallation>,
}

impl DetectedLaunchers {
    pub fn detect(settings: &Settings) -> Self {
        Self {
            prism: prism::detect(
                settings.prism_exe.as_deref(),
                settings.prism_data_dir.as_deref(),
            ),
            official: detect_official(),
            curseforge: detect_curseforge(settings.curseforge_instances_dir.as_deref()),
        }
    }

    pub fn is_installed(&self, kind: LauncherKind) -> bool {
        match kind {
            LauncherKind::Prism => self.prism.is_some(),
            LauncherKind::Official => self.official.is_some(),
            LauncherKind::CurseForge => self.curseforge.is_some(),
        }
    }

    pub fn installed_count(&self) -> usize {
        LauncherKind::ALL
            .into_iter()
            .filter(|&kind| self.is_installed(kind))
            .count()
    }

    pub fn active_kind(&self, preferred: Option<LauncherKind>) -> Option<LauncherKind> {
        if let Some(kind) = preferred
            && self.is_installed(kind)
        {
            return Some(kind);
        }
        LauncherKind::ALL
            .into_iter()
            .find(|&kind| self.is_installed(kind))
    }

    pub fn display_path(&self, kind: LauncherKind) -> Option<String> {
        match kind {
            LauncherKind::Prism => self.prism.as_ref().map(PrismInstallation::display_path),
            LauncherKind::Official => self
                .official
                .as_ref()
                .map(OfficialInstallation::display_path),
            LauncherKind::CurseForge => self
                .curseforge
                .as_ref()
                .map(CurseForgeInstallation::display_path),
        }
    }

    pub fn instance_dir(
        &self,
        kind: LauncherKind,
        root: &Path,
        instance_id: &str,
    ) -> Option<PathBuf> {
        match kind {
            LauncherKind::Prism => self.prism.as_ref().map(|p| p.instance_dir(instance_id)),
            LauncherKind::Official => self
                .official
                .as_ref()
                .map(|o| o.instance_dir(root, instance_id)),
            LauncherKind::CurseForge => self
                .curseforge
                .as_ref()
                .map(|c| c.instance_dir(instance_id)),
        }
    }

    pub fn minecraft_dir(
        &self,
        kind: LauncherKind,
        root: &Path,
        instance_id: &str,
    ) -> Option<PathBuf> {
        match kind {
            LauncherKind::Prism => self.prism.as_ref().map(|p| p.minecraft_dir(instance_id)),
            LauncherKind::Official => self
                .official
                .as_ref()
                .map(|o| o.minecraft_dir(root, instance_id)),
            LauncherKind::CurseForge => self
                .curseforge
                .as_ref()
                .map(|c| c.minecraft_dir(instance_id)),
        }
    }

    pub fn latest_log_path(
        &self,
        kind: LauncherKind,
        root: &Path,
        instance_id: &str,
    ) -> Option<PathBuf> {
        match kind {
            LauncherKind::Prism => self.prism.as_ref().map(|p| p.latest_log_path(instance_id)),
            LauncherKind::Official => self
                .official
                .as_ref()
                .map(|o| o.latest_log_path(root, instance_id)),
            LauncherKind::CurseForge => self
                .curseforge
                .as_ref()
                .map(|c| c.latest_log_path(instance_id)),
        }
    }

    pub fn instance_exists(&self, kind: LauncherKind, root: &Path, instance_id: &str) -> bool {
        match kind {
            LauncherKind::Prism => self
                .prism
                .as_ref()
                .is_some_and(|p| p.instance_exists(instance_id)),
            LauncherKind::Official => self
                .official
                .as_ref()
                .is_some_and(|o| o.instance_exists(root, instance_id)),
            LauncherKind::CurseForge => self
                .curseforge
                .as_ref()
                .is_some_and(|c| c.instance_exists(instance_id)),
        }
    }

    pub fn open_launcher(&self, kind: LauncherKind) -> Result<()> {
        match kind {
            LauncherKind::Prism => self
                .prism
                .as_ref()
                .context("Prism Launcher no está instalado")?
                .open_prism(),
            LauncherKind::Official => self
                .official
                .as_ref()
                .context("Minecraft Launcher no está instalado")?
                .open_launcher(),
            LauncherKind::CurseForge => self
                .curseforge
                .as_ref()
                .context("CurseForge no está instalado")?
                .open_launcher(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UninstallSummary {
    pub removed_prism: bool,
    pub removed_official: bool,
    pub removed_curseforge: bool,
    pub cleaned_data_dir: bool,
}

/// Removes Dreamsborne-managed instances from Prism, Official Minecraft Launcher, and CurseForge,
/// plus all Dreamsborne Launcher local data/cache without touching any other user profiles or worlds.
pub fn uninstall_everything(
    root: &Path,
    settings: &Settings,
    detected: &DetectedLaunchers,
) -> Result<UninstallSummary> {
    let instance_id = &settings.prism_instance;
    ensure!(
        is_safe_instance_id(instance_id),
        "Nombre de instancia inválido"
    );

    let mut summary = UninstallSummary::default();

    if let Some(prism) = &detected.prism {
        summary.removed_prism = prism.remove_instance(instance_id)?;
    }
    if let Some(official) = &detected.official {
        summary.removed_official = official.remove_instance(root, instance_id)?;
    } else if let Some(dot_mc) = default_dot_minecraft() {
        let mut removed = false;
        for profile_file in profile_files(&dot_mc) {
            if remove_official_profile(&profile_file).unwrap_or(false) {
                removed = true;
            }
        }
        summary.removed_official = removed;
    }
    if let Some(cf) = &detected.curseforge {
        summary.removed_curseforge = cf.remove_instance(instance_id)?;
    }

    // Clean Dreamsborne's own launcher directory contents right away.
    for subdir in ["cache", "instances"] {
        let _ = remove_dir_safe(&root.join(subdir));
    }
    for file in [
        "pack.json",
        "launcher.json",
        "dev-pack.json",
        "installed-pack",
        "managed-files.json",
        "settings.json",
        "banner.png",
        "banner.jpg",
    ] {
        let path = root.join(file);
        if path.is_file() {
            let _ = fs::remove_file(path);
        }
    }
    summary.cleaned_data_dir = true;
    Ok(summary)
}

/// Schedules deletion of the running Dreamsborne Launcher binary and its data directory once
/// the process exits. Strictly guards the data directory basename so it can never touch unrelated folders.
pub fn schedule_self_delete(root: &Path) -> Result<()> {
    let exe = env::current_exe().context("No se pudo ubicar el ejecutable actual")?;
    let safe_root = is_expected_launcher_data_dir(root).then(|| root.to_path_buf());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let exe_str = exe.to_string_lossy().replace('"', "");
        let mut script = format!("ping 127.0.0.1 -n 2 > NUL & del /F /Q \"{exe_str}\"");
        if let Some(dir) = safe_root {
            let dir_str = dir.to_string_lossy().replace('"', "");
            script.push_str(&format!(" & rmdir /S /Q \"{dir_str}\""));
        }
        Command::new("cmd.exe")
            .args(["/C", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .context("No se pudo programar la desinstalación del ejecutable")?;
    }

    #[cfg(unix)]
    {
        let mut cmd = Command::new("sh");
        if let Some(dir) = safe_root {
            cmd.args([
                "-c",
                "sleep 1; rm -f \"$1\"; rm -rf \"$2\"",
                "_",
                &exe.to_string_lossy(),
                &dir.to_string_lossy(),
            ]);
        } else {
            cmd.args(["-c", "sleep 1; rm -f \"$1\"", "_", &exe.to_string_lossy()]);
        }
        cmd.spawn()
            .context("No se pudo programar la desinstalación del ejecutable")?;
    }

    Ok(())
}

fn is_expected_launcher_data_dir(path: &Path) -> bool {
    path.is_absolute()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| {
                name == crate::channel::DATA_DIR_NAME || name == crate::channel::DATA_DIR_NAME_UNIX
            })
}

fn remove_dir_safe(dir: &Path) -> Result<bool> {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return Ok(false);
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Ok(false);
    }
    fs::remove_dir_all(dir)?;
    Ok(true)
}

fn default_dot_minecraft() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join(".minecraft"))
    }
    #[cfg(target_os = "macos")]
    {
        env::var_os("HOME").map(|dir| {
            PathBuf::from(dir)
                .join("Library")
                .join("Application Support")
                .join("minecraft")
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        env::var_os("HOME").map(|dir| PathBuf::from(dir).join(".minecraft"))
    }
}

#[cfg(windows)]
fn detect_official() -> Option<OfficialInstallation> {
    let dot_minecraft = default_dot_minecraft()?;
    let mut candidates = vec![PathBuf::from(
        r"C:\XboxGames\Minecraft Launcher\Content\Minecraft.exe",
    )];
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local)
                .join("Microsoft")
                .join("WindowsApps")
                .join("Minecraft.exe"),
        );
    }
    if let Some(pf86) = env::var_os("ProgramFiles(x86)") {
        candidates.push(
            PathBuf::from(pf86)
                .join("Minecraft Launcher")
                .join("MinecraftLauncher.exe"),
        );
    }
    if let Some(pf) = env::var_os("ProgramFiles") {
        candidates.push(
            PathBuf::from(pf)
                .join("Minecraft Launcher")
                .join("MinecraftLauncher.exe"),
        );
    }
    if let Some(found) = prism::find_in_path("Minecraft.exe")
        .or_else(|| prism::find_in_path("MinecraftLauncher.exe"))
    {
        candidates.push(found);
    }

    if let Some(exe) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(OfficialInstallation {
            executable: OfficialExecutable::Binary(exe),
            dot_minecraft,
        });
    }

    if !profile_files(&dot_minecraft).is_empty() {
        return Some(OfficialInstallation {
            executable: OfficialExecutable::WindowsStoreApp,
            dot_minecraft,
        });
    }

    None
}

#[cfg(target_os = "macos")]
fn detect_official() -> Option<OfficialInstallation> {
    let dot_minecraft = default_dot_minecraft()?;
    let mut apps = vec![PathBuf::from("/Applications/Minecraft.app")];
    if let Some(home) = env::var_os("HOME") {
        apps.push(PathBuf::from(home).join("Applications").join("Minecraft.app"));
    }
    let app = apps.into_iter().find(|p| p.is_dir())?;
    Some(OfficialInstallation {
        executable: OfficialExecutable::AppBundle(app),
        dot_minecraft,
    })
}

#[cfg(all(unix, not(target_os = "macos")))]
fn detect_official() -> Option<OfficialInstallation> {
    let dot_minecraft = default_dot_minecraft()?;
    if let Some(exe) = prism::find_in_path("minecraft-launcher") {
        return Some(OfficialInstallation {
            executable: OfficialExecutable::Binary(exe),
            dot_minecraft,
        });
    }
    let usr_bin = PathBuf::from("/usr/bin/minecraft-launcher");
    if usr_bin.is_file() {
        return Some(OfficialInstallation {
            executable: OfficialExecutable::Binary(usr_bin),
            dot_minecraft,
        });
    }
    if let Some(home) = env::var_os("HOME") {
        let flatpak_dir = PathBuf::from(home)
            .join(".var")
            .join("app")
            .join("com.mojang.Minecraft");
        if flatpak_dir.is_dir() && prism::find_in_path("flatpak").is_some() {
            return Some(OfficialInstallation {
                executable: OfficialExecutable::Flatpak,
                dot_minecraft: flatpak_dir.join(".minecraft"),
            });
        }
    }
    None
}

#[cfg(windows)]
fn detect_curseforge(override_instances_dir: Option<&str>) -> Option<CurseForgeInstallation> {
    let app_data_dir = env::var_os("APPDATA").map(|d| PathBuf::from(d).join("CurseForge"))?;
    let mut candidates = Vec::new();
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        let local_pb = PathBuf::from(local);
        candidates.push(
            local_pb
                .join("Programs")
                .join("CurseForge Windows")
                .join("CurseForge.exe"),
        );
        candidates.push(
            local_pb
                .join("Programs")
                .join("CurseForge")
                .join("CurseForge.exe"),
        );
    }
    if let Some(pf) = env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(pf).join("CurseForge").join("CurseForge.exe"));
    }
    if let Some(found) = prism::find_in_path("CurseForge.exe") {
        candidates.push(found);
    }
    let exe = candidates.into_iter().find(|p| p.is_file())?;
    let instances_dir = resolve_curseforge_instances_dir(&app_data_dir, override_instances_dir)?;
    Some(CurseForgeInstallation {
        executable: CurseForgeExecutable::Binary(exe),
        app_data_dir,
        instances_dir,
    })
}

#[cfg(target_os = "macos")]
fn detect_curseforge(override_instances_dir: Option<&str>) -> Option<CurseForgeInstallation> {
    let home = PathBuf::from(env::var_os("HOME")?);
    let app_data_dir = home
        .join("Library")
        .join("Application Support")
        .join("CurseForge");
    let apps = [
        PathBuf::from("/Applications/CurseForge.app"),
        home.join("Applications").join("CurseForge.app"),
    ];
    let app = apps.into_iter().find(|p| p.is_dir())?;
    let instances_dir = resolve_curseforge_instances_dir(&app_data_dir, override_instances_dir)?;
    Some(CurseForgeInstallation {
        executable: CurseForgeExecutable::AppBundle(app),
        app_data_dir,
        instances_dir,
    })
}

#[cfg(all(unix, not(target_os = "macos")))]
fn detect_curseforge(override_instances_dir: Option<&str>) -> Option<CurseForgeInstallation> {
    let home = PathBuf::from(env::var_os("HOME")?);
    let app_data_dir = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"))
        .join("CurseForge");
    let mut candidates = vec![
        PathBuf::from("/opt/CurseForge/curseforge"),
        home.join(".local").join("bin").join("curseforge"),
    ];
    if let Some(found) = prism::find_in_path("curseforge") {
        candidates.push(found);
    }
    let exe = candidates.into_iter().find(|p| p.is_file())?;
    let instances_dir = resolve_curseforge_instances_dir(&app_data_dir, override_instances_dir)?;
    Some(CurseForgeInstallation {
        executable: CurseForgeExecutable::Binary(exe),
        app_data_dir,
        instances_dir,
    })
}

fn resolve_curseforge_instances_dir(
    app_data_dir: &Path,
    override_dir: Option<&str>,
) -> Option<PathBuf> {
    if let Some(raw) = override_dir.map(str::trim).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(raw));
    }

    // Prefer the exact Instances directory already recorded by CurseForge in MinecraftGameInstance.json.
    let registry = app_data_dir
        .join("agent")
        .join("GameInstances")
        .join("MinecraftGameInstance.json");
    if let Ok(raw) = fs::read_to_string(&registry)
        && let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw)
    {
        for item in items {
            if let Some(install_path) = item.get("installPath").and_then(Value::as_str) {
                let trimmed = install_path.trim_end_matches(['\\', '/']);
                if let Some(parent) = Path::new(trimmed).parent()
                    && !parent.as_os_str().is_empty()
                {
                    return Some(parent.to_path_buf());
                }
            }
        }
    }

    #[cfg(windows)]
    let home = env::var_os("USERPROFILE").map(PathBuf::from)?;
    #[cfg(not(windows))]
    let home = env::var_os("HOME").map(PathBuf::from)?;

    let docs_cf = home
        .join("Documents")
        .join("curseforge")
        .join("minecraft")
        .join("Instances");
    if docs_cf.is_dir() {
        return Some(docs_cf);
    }
    Some(home.join("curseforge").join("minecraft").join("Instances"))
}

fn profile_files(dot_minecraft: &Path) -> Vec<PathBuf> {
    [
        dot_minecraft.join("launcher_profiles.json"),
        dot_minecraft.join("launcher_profiles_microsoft_store.json"),
    ]
    .into_iter()
    .filter(|p| p.is_file())
    .collect()
}

fn profile_files_to_update(dot_minecraft: &Path) -> Vec<PathBuf> {
    let existing = profile_files(dot_minecraft);
    if existing.is_empty() {
        vec![dot_minecraft.join("launcher_profiles.json")]
    } else {
        existing
    }
}

fn upsert_official_profile(
    profile_file: &Path,
    display_name: &str,
    version_id: &str,
    game_dir: &Path,
    java_args: &str,
    now_iso: &str,
) -> Result<()> {
    let mut root: Value = if profile_file.is_file() {
        serde_json::from_str(&fs::read_to_string(profile_file)?)
            .context("launcher_profiles.json contiene JSON inválido")?
    } else {
        json!({
            "profiles": {},
            "settings": {},
            "version": 3
        })
    };

    let obj = root
        .as_object_mut()
        .context("launcher_profiles.json no es un objeto JSON")?;
    let profiles = obj
        .entry("profiles")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .context("El campo 'profiles' de launcher_profiles.json no es un objeto")?;

    let created = profiles
        .get(OFFICIAL_PROFILE_KEY)
        .and_then(|v| v.get("created"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| now_iso.to_owned());

    let icon_data_uri = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(OFFICIAL_ICON_PNG)
    );

    profiles.insert(
        OFFICIAL_PROFILE_KEY.to_owned(),
        json!({
            "created": created,
            "gameDir": game_dir.to_string_lossy(),
            "icon": icon_data_uri,
            "javaArgs": java_args,
            "lastUsed": now_iso,
            "lastVersionId": version_id,
            "name": display_name,
            "type": "custom"
        }),
    );

    write_json_atomic(profile_file, &root)
}

fn remove_official_profile(profile_file: &Path) -> Result<bool> {
    if !profile_file.is_file() {
        return Ok(false);
    }
    let mut root: Value = serde_json::from_str(&fs::read_to_string(profile_file)?)
        .context("launcher_profiles.json contiene JSON inválido")?;
    let Some(profiles) = root.get_mut("profiles").and_then(Value::as_object_mut) else {
        return Ok(false);
    };
    let removed = profiles.remove(OFFICIAL_PROFILE_KEY).is_some();
    if removed {
        write_json_atomic(profile_file, &root)?;
    }
    Ok(removed)
}

#[allow(clippy::too_many_arguments)]
fn build_curseforge_instance_entry(
    existing: Option<&Map<String, Value>>,
    instance_dir: &Path,
    display_name: &str,
    minecraft: &str,
    fabric: &str,
    version_json_str: &str,
    settings: &Settings,
    resource_pack_zip: Option<&Path>,
    server: Option<&str>,
    managed_shaderpacks: &[String],
) -> Value {
    let mut install_path = instance_dir.to_string_lossy().into_owned();
    let sep = std::path::MAIN_SEPARATOR;
    if !install_path.ends_with(sep) {
        install_path.push(sep);
    }

    let guid = existing
        .and_then(|m| m.get("guid"))
        .and_then(Value::as_str)
        .unwrap_or(CURSEFORGE_INSTANCE_GUID)
        .to_owned();
    let install_date = existing
        .and_then(|m| m.get("installDate"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(utc_now_iso8601);
    let last_played = existing
        .and_then(|m| m.get("lastPlayed"))
        .and_then(Value::as_str)
        .unwrap_or("0001-01-01T00:00:00")
        .to_owned();
    let played_count = existing
        .and_then(|m| m.get("playedCount"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let time_played = existing
        .and_then(|m| m.get("timePlayed"))
        .and_then(Value::as_u64)
        .unwrap_or(0);

    let pack_zip_arg = pack_zip_arg_for_java_args(instance_dir, resource_pack_zip);
    let java_args = format_dreamsborne_jvm_args(pack_zip_arg, server, managed_shaderpacks);
    let java_args_val = if java_args.is_empty() {
        Value::Null
    } else {
        Value::String(java_args)
    };

    let base_mod_loader = json!({
        "forgeVersion": fabric,
        "name": format!("fabric-{fabric}-{minecraft}"),
        "type": 4,
        "downloadUrl": format!("https://maven.fabricmc.net/net/fabricmc/fabric-loader/{fabric}/fabric-loader-{fabric}.jar"),
        "filename": format!("fabric-loader-{fabric}.jar"),
        "installMethod": 4,
        "latest": false,
        "recommended": true,
        "versionJson": version_json_str,
        "librariesInstallLocation": format!("{{0}}libraries/net/fabricmc/fabric-loader/{fabric}"),
        "minecraftVersion": minecraft
    });
    let sync_profile = json!({
        "PreferenceEnabled": false,
        "PreferenceAutoSync": true,
        "PreferenceAutoDelete": false,
        "PreferenceBackupSavedVariables": false,
        "GameInstanceGuid": "00000000-0000-0000-0000-000000000000",
        "SyncProfileID": 0,
        "SavedVariablesProfile": Value::Null,
        "LastSyncDate": "0001-01-01T00:00:00"
    });

    let mut map = Map::new();
    map.insert("baseModLoader".into(), base_mod_loader);
    map.insert("isUnlocked".into(), Value::Bool(true));
    map.insert("javaArgsOverride".into(), java_args_val);
    map.insert("lastPlayed".into(), Value::String(last_played));
    map.insert("playedCount".into(), json!(played_count));
    map.insert("timePlayed".into(), json!(time_played));
    map.insert("manifest".into(), Value::Null);
    map.insert("fileDate".into(), Value::String("0001-01-01T00:00:00".into()));
    map.insert("installedModpack".into(), Value::Null);
    map.insert("projectID".into(), json!(0));
    map.insert("fileID".into(), json!(0));
    map.insert("customAuthor".into(), Value::Null);
    map.insert("modpackOverrides".into(), Value::Null);
    map.insert("isMemoryOverride".into(), Value::Bool(true));
    map.insert("allocatedMemory".into(), json!(settings.memory_gb * 1024));
    map.insert("profileImagePath".into(), Value::Null);
    map.insert("groupId".into(), Value::Null);
    map.insert("isVanilla".into(), Value::Bool(false));
    map.insert("guid".into(), Value::String(guid));
    map.insert("gameTypeID".into(), json!(432));
    map.insert("installPath".into(), Value::String(install_path));
    map.insert("name".into(), Value::String(display_name.to_owned()));
    map.insert("cachedScans".into(), Value::Null);
    map.insert("isValid".into(), Value::Bool(true));
    map.insert("lastPreviousMatchUpdate".into(), Value::String("0001-01-01T00:00:00".into()));
    map.insert("lastRefreshAttempt".into(), Value::String("0001-01-01T00:00:00".into()));
    map.insert("isEnabled".into(), Value::Bool(true));
    map.insert("gameVersion".into(), Value::String(minecraft.to_owned()));
    map.insert("gameVersionFlavor".into(), Value::Null);
    map.insert("gameVersionTypeId".into(), Value::Null);
    map.insert("preferenceAlternateFile".into(), Value::Bool(false));
    map.insert("preferenceAutoInstallUpdates".into(), Value::Bool(false));
    map.insert("preferenceDeleteOrphanedDependencies".into(), Value::Bool(false));
    map.insert("preferenceDeleteSavedVariables".into(), Value::Bool(false));
    map.insert("preferenceReleaseType".into(), json!(1));
    map.insert("preferenceModdingFolderPath".into(), Value::Null);
    map.insert("syncProfile".into(), sync_profile);
    map.insert("installDate".into(), Value::String(install_date));
    map.insert("installedAddons".into(), Value::Array(Vec::new()));
    map.insert("installedGamePrerequisites".into(), Value::Null);
    map.insert("wasNameManuallyChanged".into(), Value::Bool(false));
    map.insert("wasGameVersionTypeIdManuallyChanged".into(), Value::Bool(false));
    Value::Object(map)
}

fn upsert_curseforge_registry(registry_file: &Path, entry: &Value) -> Result<()> {
    let mut list: Vec<Value> = if registry_file.is_file() {
        serde_json::from_str(&fs::read_to_string(registry_file)?)
            .context("MinecraftGameInstance.json de CurseForge contiene JSON inválido")?
    } else {
        Vec::new()
    };

    let target_guid = entry.get("guid").and_then(Value::as_str).unwrap_or_default();
    let target_path = normalize_path_key(
        entry
            .get("installPath")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );

    if let Some(slot) = list.iter_mut().find(|item| {
        item.get("guid").and_then(Value::as_str) == Some(target_guid)
            || item
                .get("installPath")
                .and_then(Value::as_str)
                .is_some_and(|p| normalize_path_key(p) == target_path)
    }) {
        *slot = entry.clone();
    } else {
        list.push(entry.clone());
    }

    write_json_atomic(registry_file, &Value::Array(list))
}

fn remove_from_curseforge_registry(registry_file: &Path, instance_dir: &Path) -> Result<bool> {
    if !registry_file.is_file() {
        return Ok(false);
    }
    let mut list: Vec<Value> = serde_json::from_str(&fs::read_to_string(registry_file)?)
        .context("MinecraftGameInstance.json de CurseForge contiene JSON inválido")?;
    let target_path = normalize_path_key(&instance_dir.to_string_lossy());
    let before = list.len();
    list.retain(|item| {
        let same_guid =
            item.get("guid").and_then(Value::as_str) == Some(CURSEFORGE_INSTANCE_GUID);
        let same_path = item
            .get("installPath")
            .and_then(Value::as_str)
            .is_some_and(|p| normalize_path_key(p) == target_path);
        !(same_guid || same_path)
    });
    let removed = list.len() != before;
    if removed {
        write_json_atomic(registry_file, &Value::Array(list))?;
    }
    Ok(removed)
}

fn normalize_path_key(raw: &str) -> String {
    raw.trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

/// Official Minecraft Launcher (and CurseForge, which delegates to it) keeps literal `"` quotes
/// inside `javaArgs` tokens when spawning `javaw.exe`, turning `"-Ddreamsborne.packZip=..."`
/// into an unresolvable main class (`Exit code 1`). `dreams-core`'s `ManagedServerPack` already
/// loads `<gameDir>/dreamsborne-pack/server-pack.zip` natively without `-Ddreamsborne.packZip`,
/// so omit the flag whenever the pack lives at that default location or its path has whitespace.
fn pack_zip_arg_for_java_args<'a>(
    game_dir: &Path,
    resource_pack_zip: Option<&'a Path>,
) -> Option<&'a Path> {
    let rp = resource_pack_zip?;
    let default_rp = game_dir.join("dreamsborne-pack").join("server-pack.zip");
    if normalize_path_key(&rp.to_string_lossy()) == normalize_path_key(&default_rp.to_string_lossy())
    {
        return None;
    }
    if rp.to_string_lossy().chars().any(char::is_whitespace) {
        return None;
    }
    Some(rp)
}

pub fn load_fabric_profile_json(root: &Path, minecraft: &str, fabric: &str) -> Result<Value> {
    ensure!(
        is_safe_version_id(minecraft) && is_safe_version_id(fabric),
        "Versión de Minecraft o Fabric inválida"
    );
    let cache_dir = root.join("cache");
    fs::create_dir_all(&cache_dir)?;
    let cached_path = cache_dir.join(format!("fabric-profile-{minecraft}-{fabric}.json"));
    if cached_path.is_file()
        && let Ok(raw) = fs::read_to_string(&cached_path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && val.get("id").and_then(Value::as_str).is_some()
        && val.get("mainClass").and_then(Value::as_str).is_some()
    {
        return Ok(val);
    }

    let url = https_url(&format!(
        "https://meta.fabricmc.net/v2/versions/loader/{minecraft}/{fabric}/profile/json"
    ))?;
    let mut body = Vec::new();
    get_response(&https(), &url, None)
        .with_context(|| {
            format!("No se pudo descargar el perfil de Fabric {fabric} para Minecraft {minecraft}")
        })?
        .into_body()
        .into_reader()
        .take(FABRIC_PROFILE_MAX_BYTES + 1)
        .read_to_end(&mut body)?;
    ensure!(
        body.len() as u64 <= FABRIC_PROFILE_MAX_BYTES,
        "El perfil JSON de Fabric supera el tamaño permitido"
    );
    let parsed: Value =
        serde_json::from_slice(&body).context("El perfil JSON de Fabric es inválido")?;
    ensure!(
        parsed.get("id").and_then(Value::as_str).is_some()
            && parsed.get("mainClass").and_then(Value::as_str).is_some(),
        "El perfil JSON de Fabric está incompleto"
    );
    write_json_atomic(&cached_path, &parsed)?;
    Ok(parsed)
}

fn is_safe_version_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_+".contains(&b))
}

fn read_json_object(path: &Path) -> Result<Map<String, Value>> {
    let parsed: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    match parsed {
        Value::Object(map) => Ok(map),
        _ => bail!("Se esperaba un objeto JSON"),
    }
}

fn write_json_atomic(path: &Path, value: &Value) -> Result<()> {
    let parent = path
        .parent()
        .context("La ruta destino no tiene carpeta padre")?;
    fs::create_dir_all(parent)?;
    let bytes = serde_json::to_vec_pretty(value)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

fn utc_now_iso8601() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;

    // Civil date from days since 1970-01-01 (Howard Hinnant algorithm).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}.000Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed_cached_fabric_profile(root: &Path, mc: &str, fabric: &str) -> Result<()> {
        let cache = root.join("cache");
        fs::create_dir_all(&cache)?;
        let profile = json!({
            "id": format!("fabric-loader-{fabric}-{mc}"),
            "inheritsFrom": mc,
            "type": "release",
            "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
            "libraries": []
        });
        fs::write(
            cache.join(format!("fabric-profile-{mc}-{fabric}.json")),
            serde_json::to_vec_pretty(&profile)?,
        )?;
        Ok(())
    }

    #[test]
    fn active_kind_prefers_prism_and_respects_user_preference() {
        let fake_prism = PrismInstallation {
            executable: prism::PrismExecutable::Binary(PathBuf::from("prism")),
            data_dir: PathBuf::from("prism-data"),
        };
        let fake_official = OfficialInstallation {
            executable: OfficialExecutable::Binary(PathBuf::from("mc")),
            dot_minecraft: PathBuf::from(".minecraft"),
        };
        let fake_cf = CurseForgeInstallation {
            executable: CurseForgeExecutable::Binary(PathBuf::from("cf")),
            app_data_dir: PathBuf::from("cf-data"),
            instances_dir: PathBuf::from("cf-instances"),
        };

        let all = DetectedLaunchers {
            prism: Some(fake_prism),
            official: Some(fake_official.clone()),
            curseforge: Some(fake_cf.clone()),
        };
        assert_eq!(all.active_kind(None), Some(LauncherKind::Prism));
        assert_eq!(
            all.active_kind(Some(LauncherKind::CurseForge)),
            Some(LauncherKind::CurseForge)
        );

        let no_prism = DetectedLaunchers {
            prism: None,
            official: Some(fake_official),
            curseforge: Some(fake_cf),
        };
        assert_eq!(
            no_prism.active_kind(Some(LauncherKind::Prism)),
            Some(LauncherKind::Official)
        );
    }

    #[test]
    fn official_profile_upsert_and_uninstall_preserve_user_profiles() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("Dreamsborne SMP Launcher");
        let dot_mc = dir.path().join(".minecraft");
        fs::create_dir_all(&dot_mc)?;
        seed_cached_fabric_profile(&root, "26.3", "0.20.0")?;

        fs::write(
            dot_mc.join("launcher_profiles.json"),
            serde_json::to_vec_pretty(&json!({
                "profiles": {
                    "vanilla-user": {
                        "name": "Mi Mundo Survival",
                        "lastVersionId": "latest-release",
                        "type": "custom"
                    }
                },
                "settings": { "keepLauncherOpen": true },
                "version": 3
            }))?,
        )?;

        let official = OfficialInstallation {
            executable: OfficialExecutable::Binary(dir.path().join("Minecraft.exe")),
            dot_minecraft: dot_mc.clone(),
        };
        let settings = Settings::default();
        let rp = official
            .minecraft_dir(&root, "Dreamsborne-SMP")
            .join("dreamsborne-pack/server-pack.zip");

        official.ensure_instance_files(
            &root,
            "Dreamsborne-SMP",
            "Dreamsborne SMP",
            "26.3",
            "0.20.0",
            &settings,
            Some(&rp),
            Some("play.dreamsborne.example:25565"),
            &[],
        )?;

        assert!(
            dot_mc
                .join("versions/fabric-loader-0.20.0-26.3/fabric-loader-0.20.0-26.3.json")
                .is_file()
        );
        assert!(official.instance_exists(&root, "Dreamsborne-SMP"));

        let parsed: Value =
            serde_json::from_str(&fs::read_to_string(dot_mc.join("launcher_profiles.json"))?)?;
        assert!(parsed["profiles"]["vanilla-user"].is_object());
        assert_eq!(parsed["profiles"][OFFICIAL_PROFILE_KEY]["name"], "Dreamsborne SMP");
        assert!(
            parsed["profiles"][OFFICIAL_PROFILE_KEY]["icon"]
                .as_str()
                .unwrap_or_default()
                .starts_with("data:image/png;base64,")
        );
        let java_args = parsed["profiles"][OFFICIAL_PROFILE_KEY]["javaArgs"]
            .as_str()
            .unwrap();
        assert!(java_args.contains("-Ddreamsborne.server=play.dreamsborne.example:25565"));
        assert!(
            !java_args.contains('"'),
            "Official launcher javaArgs must never contain quoted tokens (causes Exit Code 1): {java_args}"
        );
        assert!(
            !java_args.contains("-Ddreamsborne.packZip="),
            "Default dreamsborne-pack/server-pack.zip is discovered by dreams-core natively: {java_args}"
        );

        assert!(official.remove_instance(&root, "Dreamsborne-SMP")?);
        let after: Value =
            serde_json::from_str(&fs::read_to_string(dot_mc.join("launcher_profiles.json"))?)?;
        assert!(after["profiles"]["vanilla-user"].is_object());
        assert!(after["profiles"].get(OFFICIAL_PROFILE_KEY).is_none());
        assert!(!official.instance_dir(&root, "Dreamsborne-SMP").exists());
        Ok(())
    }

    #[test]
    fn curseforge_instance_upsert_and_uninstall_preserve_other_instances() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("launcher");
        let cf_data = dir.path().join("cf-appdata");
        let cf_instances = dir.path().join("cf-instances");
        fs::create_dir_all(cf_data.join("agent/GameInstances"))?;
        seed_cached_fabric_profile(&root, "26.3", "0.20.0")?;

        let registry = cf_data.join("agent/GameInstances/MinecraftGameInstance.json");
        fs::write(
            &registry,
            serde_json::to_vec_pretty(&json!([
                {
                    "guid": "11111111-1111-1111-1111-111111111111",
                    "name": "Other Modpack",
                    "installPath": cf_instances.join("Other").to_string_lossy()
                }
            ]))?,
        )?;

        let cf = CurseForgeInstallation {
            executable: CurseForgeExecutable::Binary(dir.path().join("CurseForge.exe")),
            app_data_dir: cf_data,
            instances_dir: cf_instances.clone(),
        };
        let settings = Settings {
            memory_gb: 8,
            ..Settings::default()
        };
        cf.ensure_instance_files(
            &root,
            "Dreamsborne-SMP",
            "Dreamsborne SMP",
            "26.3",
            "0.20.0",
            &settings,
            None,
            Some("play.dreamsborne.example:25565"),
            &[],
        )?;

        assert!(cf.instance_exists("Dreamsborne-SMP"));
        let items: Vec<Value> = serde_json::from_str(&fs::read_to_string(&registry)?)?;
        assert_eq!(items.len(), 2);
        assert_eq!(items[1]["baseModLoader"]["type"], 4);
        assert_eq!(items[1]["allocatedMemory"], 8192);

        assert!(cf.remove_instance("Dreamsborne-SMP")?);
        let after: Vec<Value> = serde_json::from_str(&fs::read_to_string(&registry)?)?;
        assert_eq!(after.len(), 1);
        assert_eq!(after[0]["name"], "Other Modpack");
        assert!(!cf_instances.join("Dreamsborne-SMP").exists());
        Ok(())
    }

    #[test]
    fn uninstall_everything_cleans_all_three_bridges_and_launcher_data() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join(crate::channel::DATA_DIR_NAME);
        let prism_data = dir.path().join("prism-data");
        let dot_mc = dir.path().join(".minecraft");
        let cf_data = dir.path().join("cf-appdata");
        let cf_instances = dir.path().join("cf-instances");
        seed_cached_fabric_profile(&root, "26.3", "0.20.0")?;

        let settings = Settings::default();
        let detected = DetectedLaunchers {
            prism: Some(PrismInstallation {
                executable: prism::PrismExecutable::Binary(dir.path().join("prism.exe")),
                data_dir: prism_data.clone(),
            }),
            official: Some(OfficialInstallation {
                executable: OfficialExecutable::Binary(dir.path().join("mc.exe")),
                dot_minecraft: dot_mc.clone(),
            }),
            curseforge: Some(CurseForgeInstallation {
                executable: CurseForgeExecutable::Binary(dir.path().join("cf.exe")),
                app_data_dir: cf_data,
                instances_dir: cf_instances,
            }),
        };

        prism::ensure_instance_files(
            &prism_data.join("instances").join(crate::channel::DEFAULT_INSTANCE_ID),
            crate::channel::INSTANCE_DISPLAY_NAME,
            "26.3",
            "0.20.0",
            &settings,
            None,
            None,
            &[],
        )?;
        detected.official.as_ref().unwrap().ensure_instance_files(
            &root,
            crate::channel::DEFAULT_INSTANCE_ID,
            crate::channel::INSTANCE_DISPLAY_NAME,
            "26.3",
            "0.20.0",
            &settings,
            None,
            None,
            &[],
        )?;
        detected.curseforge.as_ref().unwrap().ensure_instance_files(
            &root,
            crate::channel::DEFAULT_INSTANCE_ID,
            crate::channel::INSTANCE_DISPLAY_NAME,
            "26.3",
            "0.20.0",
            &settings,
            None,
            None,
            &[],
        )?;
        settings.save(&root)?;

        let summary = uninstall_everything(&root, &settings, &detected)?;
        assert!(summary.removed_prism);
        assert!(summary.removed_official);
        assert!(summary.removed_curseforge);
        assert!(summary.cleaned_data_dir);
        assert!(
            !prism_data
                .join("instances")
                .join(crate::channel::DEFAULT_INSTANCE_ID)
                .exists()
        );
        assert!(!root.join("settings.json").exists());
        assert!(!root.join("cache").exists());
        assert!(is_expected_launcher_data_dir(&root));
        let other_channel_dir = if crate::channel::IS_DEV {
            dir.path().join("Dreamsborne SMP Launcher")
        } else {
            dir.path().join("Dreamsborne SMP Launcher Dev")
        };
        assert!(!is_expected_launcher_data_dir(&other_channel_dir));
        assert!(!is_expected_launcher_data_dir(dir.path()));
        Ok(())
    }
}
