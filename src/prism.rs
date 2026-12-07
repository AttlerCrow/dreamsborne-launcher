use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use serde_json::json;
use tempfile::NamedTempFile;

use crate::settings::{Settings, is_safe_instance_id};

pub const DEFAULT_INSTANCE_ID: &str = "Dreamsborne-SMP";
pub const PRISM_ICON_KEY: &str = "dreamsborne";
pub const PRISM_DOWNLOAD_URL: &str = "https://prismlauncher.org/download/";

const INSTANCE_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrismExecutable {
    Binary(PathBuf),
    #[cfg(all(unix, not(target_os = "macos")))]
    Flatpak,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrismInstallation {
    pub executable: PrismExecutable,
    pub data_dir: PathBuf,
}

impl PrismInstallation {
    pub fn instances_dir(&self) -> PathBuf {
        read_prism_cfg_dir(&self.data_dir, "InstanceDir")
            .unwrap_or_else(|| self.data_dir.join("instances"))
    }

    pub fn instance_dir(&self, instance_id: &str) -> PathBuf {
        self.instances_dir().join(instance_id)
    }

    pub fn minecraft_dir(&self, instance_id: &str) -> PathBuf {
        self.instance_dir(instance_id).join("minecraft")
    }

    pub fn latest_log_path(&self, instance_id: &str) -> PathBuf {
        self.minecraft_dir(instance_id).join("logs").join("latest.log")
    }

    pub fn instance_exists(&self, instance_id: &str) -> bool {
        self.instance_dir(instance_id).join("instance.cfg").is_file()
    }

    /// Installs the official Dreamsborne `DB` icon into Prism Launcher's `icons/` directory so the
    /// managed instance shows our branded icon instead of Prism's default block.
    pub fn ensure_instance_icon(&self) -> Result<()> {
        let icons_dir = read_prism_cfg_dir(&self.data_dir, "IconsDir")
            .unwrap_or_else(|| self.data_dir.join("icons"));
        fs::create_dir_all(&icons_dir)?;
        let dst = icons_dir.join(format!("{PRISM_ICON_KEY}.png"));
        if fs::read(&dst).is_ok_and(|existing| existing == INSTANCE_ICON_PNG) {
            return Ok(());
        }
        let mut tmp = NamedTempFile::new_in(&icons_dir)?;
        tmp.write_all(INSTANCE_ICON_PNG)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&dst)?;
        Ok(())
    }

    pub fn display_path(&self) -> String {
        match &self.executable {
            PrismExecutable::Binary(path) => path.display().to_string(),
            #[cfg(all(unix, not(target_os = "macos")))]
            PrismExecutable::Flatpak => "flatpak (org.prismlauncher.PrismLauncher)".to_owned(),
        }
    }

    pub fn remove_instance(&self, instance_id: &str) -> Result<bool> {
        if !is_safe_instance_id(instance_id) {
            bail!("Nombre de instancia inválido");
        }
        let dir = self.instance_dir(instance_id);
        let Ok(meta) = fs::symlink_metadata(&dir) else {
            return Ok(false);
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Ok(false);
        }
        fs::remove_dir_all(&dir)?;
        Ok(true)
    }

    pub fn open_prism(&self) -> Result<()> {
        let mut cmd = self.base_command();
        cmd.spawn()
            .context("No se pudo abrir Prism Launcher")?;
        Ok(())
    }

    pub fn launch_instance(&self, instance_id: &str, server: Option<&str>) -> Result<()> {
        let mut cmd = self.base_command();
        cmd.arg("-l").arg(instance_id);
        if let Some(addr) = server.filter(|s| !s.trim().is_empty()) {
            cmd.arg("-s").arg(addr.trim());
        }
        cmd.spawn()
            .context("No se pudo iniciar la instancia en Prism Launcher")?;
        Ok(())
    }

    fn base_command(&self) -> Command {
        match &self.executable {
            PrismExecutable::Binary(path) => Command::new(path),
            #[cfg(all(unix, not(target_os = "macos")))]
            PrismExecutable::Flatpak => {
                let mut cmd = Command::new("flatpak");
                cmd.args(["run", "org.prismlauncher.PrismLauncher"]);
                cmd
            }
        }
    }
}

pub fn detect(override_exe: Option<&str>, override_data_dir: Option<&str>) -> Option<PrismInstallation> {
    if let Some(raw_exe) = override_exe.filter(|v| !v.trim().is_empty()) {
        let exe = PathBuf::from(raw_exe.trim());
        if exe.is_file() {
            let data_dir = override_data_dir
                .filter(|v| !v.trim().is_empty())
                .map(PathBuf::from)
                .or_else(|| resolve_data_dir_for_binary(&exe))?;
            return Some(PrismInstallation {
                executable: PrismExecutable::Binary(exe),
                data_dir,
            });
        }
    }

    let found = detect_platform()?;
    if let Some(raw_data) = override_data_dir.filter(|v| !v.trim().is_empty()) {
        return Some(PrismInstallation {
            executable: found.executable,
            data_dir: PathBuf::from(raw_data.trim()),
        });
    }
    Some(found)
}

#[cfg(windows)]
fn detect_platform() -> Option<PrismInstallation> {
    let mut candidates = Vec::new();
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        let local = PathBuf::from(local);
        candidates.push(local.join("Programs").join("PrismLauncher").join("prismlauncher.exe"));
        candidates.push(local.join("PrismLauncher").join("prismlauncher.exe"));
        candidates.push(local.join("Microsoft").join("WinGet").join("Links").join("prismlauncher.exe"));
    }
    if let Some(pf) = env::var_os("ProgramFiles") {
        let pf = PathBuf::from(pf);
        candidates.push(pf.join("PrismLauncher").join("prismlauncher.exe"));
        candidates.push(pf.join("Prism Launcher").join("prismlauncher.exe"));
    }
    if let Some(pf86) = env::var_os("ProgramFiles(x86)") {
        let pf86 = PathBuf::from(pf86);
        candidates.push(pf86.join("PrismLauncher").join("prismlauncher.exe"));
        candidates.push(pf86.join("Prism Launcher").join("prismlauncher.exe"));
    }
    if let Some(pd) = env::var_os("ProgramData") {
        candidates.push(PathBuf::from(pd).join("chocolatey").join("bin").join("prismlauncher.exe"));
    }
    if let Some(home) = env::var_os("USERPROFILE") {
        let home = PathBuf::from(home);
        candidates.push(
            home.join("scoop")
                .join("apps")
                .join("prismlauncher")
                .join("current")
                .join("prismlauncher.exe"),
        );
        candidates.push(home.join("PrismLauncher").join("prismlauncher.exe"));
    }
    if let Some(path_exe) = find_in_path("prismlauncher.exe") {
        candidates.push(path_exe);
    }

    if let Some(exe) = candidates.iter().find(|p| p.is_file()) {
        let data_dir = resolve_data_dir_for_binary(exe)?;
        return Some(PrismInstallation {
            executable: PrismExecutable::Binary(exe.clone()),
            data_dir,
        });
    }

    // Check Windows registry keys written by the official Prism Launcher installer (works for any drive/folder).
    for exe in detect_windows_registry_candidates() {
        if exe.is_file() {
            let data_dir = resolve_data_dir_for_binary(&exe)?;
            return Some(PrismInstallation {
                executable: PrismExecutable::Binary(exe),
                data_dir,
            });
        }
    }

    // Probe common installation/portable locations across all attached drives (C:..Z:).
    const DRIVE_SUBPATHS: &[&[&str]] = &[
        &["PrismLauncher"],
        &["Prism Launcher"],
        &["Program Files", "PrismLauncher"],
        &["Program Files", "Prism Launcher"],
        &["Program Files (x86)", "PrismLauncher"],
        &["Program Files (x86)", "Prism Launcher"],
        &["Programs", "PrismLauncher"],
        &["Games", "PrismLauncher"],
        &["Games", "Prism Launcher"],
        &["Juegos", "PrismLauncher"],
        &["Juegos", "Prism Launcher"],
        &["Minecraft", "PrismLauncher"],
        &["Launchers", "PrismLauncher"],
        &["Apps", "PrismLauncher"],
        &["Software", "PrismLauncher"],
        &["PortableApps", "PrismLauncher"],
        &["scoop", "apps", "prismlauncher", "current"],
    ];
    for letter in b'C'..=b'Z' {
        let root = PathBuf::from(format!("{}:\\", letter as char));
        if !root.is_dir() {
            continue;
        }
        for segments in DRIVE_SUBPATHS {
            let mut dir = root.clone();
            for segment in *segments {
                dir.push(segment);
            }
            let exe = dir.join("prismlauncher.exe");
            if exe.is_file() {
                let data_dir = resolve_data_dir_for_binary(&exe)?;
                return Some(PrismInstallation {
                    executable: PrismExecutable::Binary(exe),
                    data_dir,
                });
            }
        }
    }
    None
}

#[cfg(windows)]
fn detect_windows_registry_candidates() -> Vec<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let mut out = Vec::new();
    let uninstall_keys = [
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\PrismLauncher",
        r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\PrismLauncher",
        r"HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\PrismLauncher",
    ];
    for key in uninstall_keys {
        if let Ok(output) = Command::new("reg")
            .args(["query", key, "/v", "InstallLocation"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            && output.status.success()
            && let Some(val) = parse_reg_query_value(&String::from_utf8_lossy(&output.stdout))
        {
            out.push(PathBuf::from(val.trim_matches('"')).join("prismlauncher.exe"));
        }
        if let Ok(output) = Command::new("reg")
            .args(["query", key, "/v", "DisplayIcon"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            && output.status.success()
            && let Some(val) = parse_reg_query_value(&String::from_utf8_lossy(&output.stdout))
            && let Some(path) = extract_exe_from_command(&val)
        {
            out.push(path);
        }
    }

    let protocol_keys = [
        r"HKCU\Software\Classes\prismlauncher\shell\open\command",
        r"HKLM\Software\Classes\prismlauncher\shell\open\command",
    ];
    for key in protocol_keys {
        if let Ok(output) = Command::new("reg")
            .args(["query", key, "/ve"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            && output.status.success()
            && let Some(val) = parse_reg_query_value(&String::from_utf8_lossy(&output.stdout))
            && let Some(path) = extract_exe_from_command(&val)
        {
            out.push(path);
        }
    }
    out
}

#[cfg(any(windows, test))]
fn parse_reg_query_value(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        for marker in ["REG_EXPAND_SZ", "REG_SZ"] {
            if let Some((_, rest)) = line.split_once(marker) {
                let value = rest.trim();
                if !value.is_empty() {
                    return Some(value.to_owned());
                }
            }
        }
    }
    None
}

#[cfg(any(windows, test))]
fn extract_exe_from_command(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path_str = if let Some(after_quote) = trimmed.strip_prefix('"') {
        after_quote.split('"').next()?.trim()
    } else if let Some(idx) = trimmed.to_ascii_lowercase().find(".exe") {
        &trimmed[..idx + 4]
    } else {
        trimmed.split(',').next()?.trim()
    };
    let clean = path_str.trim().trim_end_matches(",0");
    (!clean.is_empty()).then(|| PathBuf::from(clean))
}

#[cfg(target_os = "macos")]
fn detect_platform() -> Option<PrismInstallation> {
    let mut candidates = vec![PathBuf::from(
        "/Applications/Prism Launcher.app/Contents/MacOS/prismlauncher",
    )];
    if let Some(home) = env::var_os("HOME") {
        candidates.push(
            PathBuf::from(&home)
                .join("Applications")
                .join("Prism Launcher.app")
                .join("Contents")
                .join("MacOS")
                .join("prismlauncher"),
        );
    }
    if let Some(path_exe) = find_in_path("prismlauncher") {
        candidates.push(path_exe);
    }
    let exe = candidates.into_iter().find(|p| p.is_file())?;
    let data_dir = resolve_data_dir_for_binary(&exe)?;
    Some(PrismInstallation {
        executable: PrismExecutable::Binary(exe),
        data_dir,
    })
}

#[cfg(all(unix, not(target_os = "macos")))]
fn detect_platform() -> Option<PrismInstallation> {
    if let Some(exe) = find_in_path("prismlauncher") {
        let data_dir = resolve_data_dir_for_binary(&exe)?;
        return Some(PrismInstallation {
            executable: PrismExecutable::Binary(exe),
            data_dir,
        });
    }
    if let Some(home) = env::var_os("HOME") {
        let flatpak_data = PathBuf::from(home)
            .join(".var")
            .join("app")
            .join("org.prismlauncher.PrismLauncher")
            .join("data")
            .join("PrismLauncher");
        if flatpak_data.is_dir() && find_in_path("flatpak").is_some() {
            return Some(PrismInstallation {
                executable: PrismExecutable::Flatpak,
                data_dir: flatpak_data,
            });
        }
    }
    None
}

/// Resolves a user-selected path (either `prismlauncher.exe`/`prismlauncher`, a folder containing
/// it, or a macOS `.app` bundle) into the Prism Launcher binary path.
pub fn normalize_manual_prism_path(picked: &Path) -> Option<PathBuf> {
    if picked.is_dir() {
        #[cfg(windows)]
        {
            let exe = picked.join("prismlauncher.exe");
            return exe.is_file().then_some(exe);
        }
        #[cfg(target_os = "macos")]
        {
            let bundle_exe = picked.join("Contents").join("MacOS").join("prismlauncher");
            if bundle_exe.is_file() {
                return Some(bundle_exe);
            }
            let exe = picked.join("prismlauncher");
            return exe.is_file().then_some(exe);
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let exe = picked.join("prismlauncher");
            return exe.is_file().then_some(exe);
        }
    }
    if picked.is_file() {
        let name = picked.file_name()?.to_string_lossy().to_ascii_lowercase();
        #[cfg(windows)]
        let valid = name == "prismlauncher.exe";
        #[cfg(not(windows))]
        let valid = name == "prismlauncher";
        return valid.then(|| picked.to_path_buf());
    }
    None
}

fn read_prism_cfg_dir(data_dir: &Path, key: &str) -> Option<PathBuf> {
    let raw = fs::read_to_string(data_dir.join("prismlauncher.cfg")).ok()?;
    let prefix = format!("{key}=");
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix(&prefix) {
            let value = val.trim().trim_matches('"');
            if value.is_empty() {
                return None;
            }
            let path = PathBuf::from(value);
            return Some(if path.is_absolute() {
                path
            } else {
                data_dir.join(path)
            });
        }
    }
    None
}

fn resolve_data_dir_for_binary(exe: &Path) -> Option<PathBuf> {
    // Respect Prism portable mode (portable.txt, or standalone prismlauncher.cfg + instances/).
    if let Some(parent) = exe.parent()
        && (parent.join("portable.txt").is_file()
            || (parent.join("prismlauncher.cfg").is_file() && parent.join("instances").is_dir()))
    {
        return Some(parent.to_path_buf());
    }
    #[cfg(windows)]
    {
        env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("PrismLauncher"))
    }
    #[cfg(target_os = "macos")]
    {
        env::var_os("HOME").map(|dir| {
            PathBuf::from(dir)
                .join("Library")
                .join("Application Support")
                .join("PrismLauncher")
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(xdg).join("PrismLauncher"));
        }
        env::var_os("HOME").map(|dir| {
            PathBuf::from(dir)
                .join(".local")
                .join("share")
                .join("PrismLauncher")
        })
    }
}

pub(crate) fn find_in_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(binary_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn format_dreamsborne_jvm_args(
    resource_pack_zip: Option<&Path>,
    server: Option<&str>,
) -> String {
    let mut parts = vec![
        format!("-Ddreamsborne.launcherVersion={}", env!("CARGO_PKG_VERSION")),
        "-Ddreams.shaderpacks.only=Dreamsborne-Default.zip".to_owned(),
    ];
    if let Some(addr) = server.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("-Ddreamsborne.server={addr}"));
    }
    if let Some(rp) = resource_pack_zip {
        let normalized = rp.to_string_lossy().replace('\\', "/");
        if normalized.contains(' ') {
            parts.push(format!("\"-Ddreamsborne.packZip={normalized}\""));
        } else {
            parts.push(format!("-Ddreamsborne.packZip={normalized}"));
        }
    }
    parts.join(" ")
}

/// Ensures the Prism Launcher instance directory has up-to-date `mmc-pack.json` and `instance.cfg`,
/// preserving existing user-owned Prism settings (playtime, custom Java path, UI layout, etc.).
pub fn ensure_instance_files(
    instance_dir: &Path,
    display_name: &str,
    minecraft: &str,
    fabric: &str,
    settings: &Settings,
    resource_pack_zip: Option<&Path>,
    server: Option<&str>,
) -> Result<()> {
    let mc_dir = instance_dir.join("minecraft");
    fs::create_dir_all(&mc_dir)?;

    write_mmc_pack(instance_dir, minecraft, fabric)?;
    update_instance_cfg(
        instance_dir,
        display_name,
        settings,
        resource_pack_zip,
        server,
    )?;
    Ok(())
}

fn write_mmc_pack(instance_dir: &Path, minecraft: &str, fabric: &str) -> Result<()> {
    let pack = json!({
        "components": [
            {
                "cachedName": "Minecraft",
                "important": true,
                "uid": "net.minecraft",
                "version": minecraft
            },
            {
                "cachedName": "Intermediary Mappings",
                "dependencyOnly": true,
                "uid": "net.fabricmc.intermediary",
                "version": minecraft
            },
            {
                "cachedName": "Fabric Loader",
                "uid": "net.fabricmc.fabric-loader",
                "version": fabric
            }
        ],
        "formatVersion": 1
    });
    let bytes = serde_json::to_vec_pretty(&pack)?;
    let mut tmp = NamedTempFile::new_in(instance_dir)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(instance_dir.join("mmc-pack.json"))?;
    Ok(())
}

fn update_instance_cfg(
    instance_dir: &Path,
    display_name: &str,
    settings: &Settings,
    resource_pack_zip: Option<&Path>,
    server: Option<&str>,
) -> Result<()> {
    let cfg_path = instance_dir.join("instance.cfg");
    let min_mb = ((settings.memory_gb / 2).clamp(1, 2)) * 1024;
    let max_mb = settings.memory_gb * 1024;

    let mut managed = BTreeMap::<&str, String>::new();
    managed.insert("InstanceType", "OneSix".to_owned());
    managed.insert("ConfigVersion", "1.3".to_owned());
    managed.insert("name", display_name.to_owned());
    managed.insert("OverrideMemory", "true".to_owned());
    managed.insert("MinMemAlloc", min_mb.to_string());
    managed.insert("MaxMemAlloc", max_mb.to_string());
    let jvm_args = format_dreamsborne_jvm_args(resource_pack_zip, server);
    if !jvm_args.is_empty() {
        managed.insert("OverrideJavaArgs", "true".to_owned());
        managed.insert("JvmArgs", jvm_args);
    }

    let output = if cfg_path.is_file() {
        let existing = fs::read_to_string(&cfg_path)?;
        if existing
            .lines()
            .any(|line| line.trim().eq_ignore_ascii_case("iconKey=default"))
        {
            managed.insert("iconKey", PRISM_ICON_KEY.to_owned());
        }
        merge_ini_general(&existing, &managed)
    } else {
        managed.insert("iconKey", PRISM_ICON_KEY.to_owned());
        managed.insert("AutomaticJava", "true".to_owned());
        let mut lines = vec!["[General]".to_owned()];
        for (k, v) in managed {
            lines.push(format!("{k}={v}"));
        }
        lines.join("\n") + "\n"
    };

    let mut tmp = NamedTempFile::new_in(instance_dir)?;
    tmp.write_all(output.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(&cfg_path)?;
    Ok(())
}

fn merge_ini_general(existing: &str, updates: &BTreeMap<&str, String>) -> String {
    let mut out = Vec::new();
    let mut in_general = false;
    let mut saw_general = false;
    let mut applied = std::collections::HashSet::new();

    for raw_line in existing.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_general {
                for (&k, v) in updates {
                    if !applied.contains(k) {
                        out.push(format!("{k}={v}"));
                        applied.insert(k);
                    }
                }
            }
            in_general = trimmed.eq_ignore_ascii_case("[General]");
            if in_general {
                saw_general = true;
            }
            out.push(raw_line.to_owned());
            continue;
        }
        if in_general && let Some((key, _)) = raw_line.split_once('=') {
            let key_trimmed = key.trim();
            if let Some((&k, v)) = updates.get_key_value(key_trimmed) {
                out.push(format!("{k}={v}"));
                applied.insert(k);
                continue;
            }
        }
        out.push(raw_line.to_owned());
    }

    if in_general {
        for (&k, v) in updates {
            if !applied.contains(k) {
                out.push(format!("{k}={v}"));
                applied.insert(k);
            }
        }
    } else if !saw_general {
        out.push("[General]".to_owned());
        for (&k, v) in updates {
            out.push(format!("{k}={v}"));
        }
    }

    out.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_and_updates_prism_instance_preserving_user_keys() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let inst = dir.path().join("Dreamsborne-SMP");
        let mut settings = Settings {
            memory_gb: 6,
            ..Settings::default()
        };

        let rp = inst.join("minecraft/dreamsborne-pack/server-pack.zip");
        ensure_instance_files(
            &inst,
            "Dreamsborne SMP",
            "26.3",
            "0.20.0",
            &settings,
            Some(&rp),
            Some("play.dreamsborne.example:25565"),
        )?;

        let mmc: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(inst.join("mmc-pack.json"))?)?;
        assert_eq!(mmc["formatVersion"], 1);
        assert_eq!(mmc["components"][0]["version"], "26.3");
        assert_eq!(mmc["components"][2]["version"], "0.20.0");

        let mut cfg = fs::read_to_string(inst.join("instance.cfg"))?;
        assert!(cfg.contains("MaxMemAlloc=6144"));
        assert!(cfg.contains("AutomaticJava=true"));
        assert!(cfg.contains(&format!("iconKey={PRISM_ICON_KEY}")));
        assert!(cfg.contains("-Ddreamsborne.packZip="));
        assert!(cfg.contains("-Ddreamsborne.server=play.dreamsborne.example:25565"));

        // Simulate user playtime and extra UI section added by Prism.
        cfg.push_str("totalTimePlayed=99999\n\n[UI]\nmods_Page=kept\n");
        fs::write(inst.join("instance.cfg"), cfg)?;

        settings.memory_gb = 8;
        ensure_instance_files(
            &inst,
            "Dreamsborne SMP",
            "26.3",
            "0.21.0",
            &settings,
            Some(&rp),
            Some("play.dreamsborne.example:25565"),
        )?;
        let updated = fs::read_to_string(inst.join("instance.cfg"))?;
        assert!(updated.contains("MaxMemAlloc=8192"));
        assert!(updated.contains("totalTimePlayed=99999"));
        assert!(updated.contains("[UI]\nmods_Page=kept"));
        Ok(())
    }

    #[test]
    fn parses_windows_registry_entries_in_spanish_and_english() {
        let es_cmd = "\r\nHKEY_CURRENT_USER\\Software\\Classes\\prismlauncher\\shell\\open\\command\r\n    (Predeterminado)    REG_SZ    \"D:\\Games\\PrismLauncher\\prismlauncher.exe\" \"%1\"\r\n";
        let val = parse_reg_query_value(es_cmd).expect("value parsed");
        assert_eq!(
            extract_exe_from_command(&val),
            Some(PathBuf::from(r"D:\Games\PrismLauncher\prismlauncher.exe"))
        );

        let en_loc = "    InstallLocation    REG_SZ    E:\\Launchers\\Prism Launcher\r\n";
        assert_eq!(
            parse_reg_query_value(en_loc).as_deref(),
            Some(r"E:\Launchers\Prism Launcher")
        );

        let icon = "    DisplayIcon    REG_SZ    F:\\Prism\\prismlauncher.exe,0\r\n";
        let icon_val = parse_reg_query_value(icon).expect("icon parsed");
        assert_eq!(
            extract_exe_from_command(&icon_val),
            Some(PathBuf::from(r"F:\Prism\prismlauncher.exe"))
        );
    }

    #[test]
    fn detects_portable_prism_and_custom_instance_dir() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let exe_name = if cfg!(windows) { "prismlauncher.exe" } else { "prismlauncher" };
        let exe = dir.path().join(exe_name);
        fs::write(&exe, b"")?;
        fs::create_dir_all(dir.path().join("instances"))?;
        let custom_instances = dir.path().join("custom-instances");
        fs::write(
            dir.path().join("prismlauncher.cfg"),
            format!("[General]\nInstanceDir={}\nIconsDir=my-icons\n", custom_instances.display()),
        )?;

        assert_eq!(normalize_manual_prism_path(dir.path()), Some(exe.clone()));
        assert_eq!(normalize_manual_prism_path(&exe), Some(exe.clone()));
        let wrong = dir.path().join("other.exe");
        fs::write(&wrong, b"")?;
        assert_eq!(normalize_manual_prism_path(&wrong), None);

        let found = detect(Some(&exe.display().to_string()), None).expect("detected override");
        assert_eq!(found.data_dir, dir.path());
        assert_eq!(found.instances_dir(), custom_instances);
        Ok(())
    }
}
