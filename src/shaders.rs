use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde_json::{Map, Value, json};
use tempfile::NamedTempFile;

const SHADER_CONFIG_FILE: &str = "dreams-shader.json";
const SHADERPACKS_DIR: &str = "dreams-shaderpacks";
const SELECTION_FILE: &str = "selection.json";

pub const PACK_DEFAULT: &str = "dreamsborne-default";
pub const PACK_WILD: &str = "dreamsborne-wild";

/// Graphics presets selectable from the launcher's Play page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderPreset {
    /// Shaders disabled (`modEnabled = false`). Default for new installations.
    Vanilla,
    /// `Dreamsborne-Default` with projected shadows disabled.
    Low,
    /// `Dreamsborne-Wild` with its full defaults (shadows enabled).
    High,
}

impl ShaderPreset {
    pub const ALL: [Self; 3] = [Self::Vanilla, Self::Low, Self::High];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Vanilla => "shader-preset-vanilla",
            Self::Low => "shader-preset-low",
            Self::High => "shader-preset-high",
        }
    }
}

/// Effective shader state detected from the instance's `config/` directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShaderState {
    Preset(ShaderPreset),
    /// Existing custom setup (e.g. `Dreamsborne-Dawn` or `Default` with shadows on).
    /// Preserved untouched unless the user explicitly clicks a preset.
    Custom(String),
}

fn shader_config_path(minecraft_dir: &Path) -> PathBuf {
    minecraft_dir.join("config").join(SHADER_CONFIG_FILE)
}

fn shaderpacks_settings_dir(minecraft_dir: &Path) -> PathBuf {
    minecraft_dir.join("config").join(SHADERPACKS_DIR)
}

fn selection_path(minecraft_dir: &Path) -> PathBuf {
    shaderpacks_settings_dir(minecraft_dir).join(SELECTION_FILE)
}

fn pack_profile_path(minecraft_dir: &Path, pack_id: &str) -> PathBuf {
    shaderpacks_settings_dir(minecraft_dir).join(format!("{pack_id}.json"))
}

/// Reads the current shader state from an instance without mutating any file.
/// Missing configuration defaults to [`ShaderPreset::Vanilla`] (disabled).
pub fn read_state(minecraft_dir: &Path) -> ShaderState {
    let config_path = shader_config_path(minecraft_dir);
    let config = match read_json_object(&config_path) {
        Ok(Some(map)) => map,
        Ok(None) => return ShaderState::Preset(ShaderPreset::Vanilla),
        Err(_) => return ShaderState::Custom("Custom".to_owned()),
    };

    let enabled = config
        .get("modEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !enabled {
        return ShaderState::Preset(ShaderPreset::Vanilla);
    }

    let selected_pack = read_json_object(&selection_path(minecraft_dir))
        .ok()
        .flatten()
        .and_then(|map| {
            map.get("pack")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| PACK_DEFAULT.to_owned());

    match selected_pack.as_str() {
        PACK_WILD => ShaderState::Preset(ShaderPreset::High),
        PACK_DEFAULT => {
            let shadows_on = read_profile_shadows(minecraft_dir, PACK_DEFAULT).unwrap_or_else(|| {
                config
                    .get("sunShadowsEnabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            });
            if shadows_on {
                ShaderState::Custom("Dreamsborne-Default".to_owned())
            } else {
                ShaderState::Preset(ShaderPreset::Low)
            }
        }
        other => ShaderState::Custom(pretty_pack_name(other)),
    }
}

/// Ensures brand-new instances start with Dreams-Shader disabled (`modEnabled = false`)
/// without touching any existing `config/dreams-shader.json`.
pub fn ensure_default_disabled(minecraft_dir: &Path) -> Result<()> {
    let config_path = shader_config_path(minecraft_dir);
    if config_path.exists() {
        return Ok(());
    }
    let mut map = Map::new();
    map.insert("modEnabled".to_owned(), Value::Bool(false));
    write_json_atomic(&config_path, &Value::Object(map))
        .context("No se pudo inicializar config/dreams-shader.json")
}

/// Applies an explicitly chosen preset to the instance while preserving unrelated settings
/// inside `config/dreams-shader.json` and pack profiles.
pub fn apply_preset(minecraft_dir: &Path, preset: ShaderPreset) -> Result<()> {
    let config_path = shader_config_path(minecraft_dir);
    let mut config = read_json_object(&config_path)?.unwrap_or_default();

    match preset {
        ShaderPreset::Vanilla => {
            config.insert("modEnabled".to_owned(), Value::Bool(false));
            write_json_atomic(&config_path, &Value::Object(config))
                .context("No se pudo guardar config/dreams-shader.json")?;
        }
        ShaderPreset::Low => {
            config.insert("modEnabled".to_owned(), Value::Bool(true));
            config.insert("sunShadowsEnabled".to_owned(), Value::Bool(false));
            config.insert("localSunShaftStrength".to_owned(), json!(0.0));
            config.insert("sunShaftsV2Enabled".to_owned(), Value::Bool(false));
            if let Some(fantasy) = config.get_mut("fantasy").and_then(Value::as_object_mut) {
                fantasy.insert("dungeonsEdgesEnabled".to_owned(), Value::Bool(false));
            }
            write_json_atomic(&config_path, &Value::Object(config))
                .context("No se pudo guardar config/dreams-shader.json")?;
            write_json_atomic(
                &selection_path(minecraft_dir),
                &json!({ "pack": PACK_DEFAULT }),
            )
            .context("No se pudo guardar config/dreams-shaderpacks/selection.json")?;
            update_existing_default_low_profile(minecraft_dir)?;
        }
        ShaderPreset::High => {
            config.insert("modEnabled".to_owned(), Value::Bool(true));
            config.insert("sunShadowsEnabled".to_owned(), Value::Bool(true));
            write_json_atomic(&config_path, &Value::Object(config))
                .context("No se pudo guardar config/dreams-shader.json")?;
            write_json_atomic(
                &selection_path(minecraft_dir),
                &json!({ "pack": PACK_WILD, "keepPackDefaults": true }),
            )
            .context("No se pudo guardar config/dreams-shaderpacks/selection.json")?;
            update_existing_profile_shadows(minecraft_dir, PACK_WILD, true)?;
        }
    }

    Ok(())
}

fn read_profile_shadows(minecraft_dir: &Path, pack_id: &str) -> Option<bool> {
    let root = read_json_object(&pack_profile_path(minecraft_dir, pack_id))
        .ok()
        .flatten()?;
    let selected = root.get("selectedProfile").and_then(Value::as_str)?;
    let profile = root
        .get("profiles")
        .and_then(Value::as_object)?
        .get(selected)
        .and_then(Value::as_object)?;
    profile
        .get("options")
        .and_then(Value::as_object)
        .and_then(|opts| opts.get("shadows"))
        .and_then(Value::as_bool)
        .or_else(|| {
            profile
                .get("visual")
                .and_then(Value::as_object)
                .and_then(|vis| vis.get("sunShadowsEnabled"))
                .and_then(Value::as_bool)
        })
}

fn update_existing_default_low_profile(minecraft_dir: &Path) -> Result<()> {
    let path = pack_profile_path(minecraft_dir, PACK_DEFAULT);
    let Some(mut root) = read_json_object(&path)? else {
        return Ok(());
    };
    let Some(selected) = root
        .get("selectedProfile")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Ok(());
    };
    let Some(profile) = root
        .get_mut("profiles")
        .and_then(Value::as_object_mut)
        .and_then(|profiles| profiles.get_mut(&selected))
        .and_then(Value::as_object_mut)
    else {
        return Ok(());
    };
    if let Some(visual) = profile.get_mut("visual").and_then(Value::as_object_mut) {
        visual.insert("sunShadowsEnabled".to_owned(), Value::Bool(false));
        visual.insert("localSunShaftStrength".to_owned(), json!(0.0));
        visual.insert("sunShaftsV2Enabled".to_owned(), Value::Bool(false));
        if let Some(fantasy) = visual.get_mut("fantasy").and_then(Value::as_object_mut) {
            fantasy.insert("dungeonsEdgesEnabled".to_owned(), Value::Bool(false));
        }
    }
    if let Some(options) = profile.get_mut("options").and_then(Value::as_object_mut) {
        options.insert("shadows".to_owned(), Value::Bool(false));
        options.insert("dungeonsEdges".to_owned(), Value::Bool(false));
        options.insert("sunShafts".to_owned(), json!(0.0));
        options.insert("solarRays".to_owned(), Value::Bool(false));
    }
    write_json_atomic(&path, &Value::Object(root))
        .with_context(|| format!("No se pudo actualizar {}", path.display()))
}

fn update_existing_profile_shadows(
    minecraft_dir: &Path,
    pack_id: &str,
    shadows: bool,
) -> Result<()> {
    let path = pack_profile_path(minecraft_dir, pack_id);
    let Some(mut root) = read_json_object(&path)? else {
        return Ok(());
    };
    let Some(selected) = root
        .get("selectedProfile")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Ok(());
    };
    let Some(profile) = root
        .get_mut("profiles")
        .and_then(Value::as_object_mut)
        .and_then(|profiles| profiles.get_mut(&selected))
        .and_then(Value::as_object_mut)
    else {
        return Ok(());
    };
    if let Some(visual) = profile.get_mut("visual").and_then(Value::as_object_mut) {
        visual.insert("sunShadowsEnabled".to_owned(), Value::Bool(shadows));
    }
    if let Some(options) = profile.get_mut("options").and_then(Value::as_object_mut) {
        options.insert("shadows".to_owned(), Value::Bool(shadows));
    }
    write_json_atomic(&path, &Value::Object(root))
        .with_context(|| format!("No se pudo actualizar {}", path.display()))
}

fn read_json_object(path: &Path) -> Result<Option<Map<String, Value>>> {
    match fs::read_to_string(path) {
        Ok(text) => {
            let parsed: Value = serde_json::from_str(&text)
                .with_context(|| format!("JSON inválido en {}", path.display()))?;
            Ok(parsed.as_object().cloned())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn write_json_atomic(path: &Path, value: &Value) -> Result<()> {
    let parent = path
        .parent()
        .context("Ruta de configuración de shader sin directorio padre")?;
    fs::create_dir_all(parent)?;
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

fn pretty_pack_name(pack_id: &str) -> String {
    pack_id
        .split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut out = first.to_uppercase().to_string();
                    out.push_str(chars.as_str());
                    out
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_instance_defaults_to_vanilla_and_writes_disabled_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        assert_eq!(read_state(dir.path()), ShaderState::Preset(ShaderPreset::Vanilla));

        ensure_default_disabled(dir.path())?;
        assert_eq!(read_state(dir.path()), ShaderState::Preset(ShaderPreset::Vanilla));

        // Existing customized configuration must never be touched by ensure_default_disabled.
        write_json_atomic(
            &shader_config_path(dir.path()),
            &json!({ "modEnabled": true, "uiLanguage": "SPANISH", "lodEnabled": true }),
        )?;
        write_json_atomic(
            &selection_path(dir.path()),
            &json!({ "pack": "dreamsborne-dawn" }),
        )?;
        ensure_default_disabled(dir.path())?;
        assert_eq!(
            read_state(dir.path()),
            ShaderState::Custom("Dreamsborne-Dawn".to_owned())
        );
        Ok(())
    }

    #[test]
    fn applying_presets_updates_shader_state_and_preserves_other_settings() -> Result<()> {
        let dir = tempfile::tempdir()?;
        write_json_atomic(
            &shader_config_path(dir.path()),
            &json!({ "modEnabled": false, "uiLanguage": "SPANISH", "lodDistanceChunks": 256 }),
        )?;
        write_json_atomic(
            &pack_profile_path(dir.path(), PACK_DEFAULT),
            &json!({
                "selectedProfile": "Default",
                "profiles": {
                    "Default": {
                        "visual": { "sunShadowsEnabled": true, "waterClarity": 0.55 },
                        "options": { "shadows": true, "waterFoam": true }
                    }
                }
            }),
        )?;

        apply_preset(dir.path(), ShaderPreset::Low)?;
        assert_eq!(read_state(dir.path()), ShaderState::Preset(ShaderPreset::Low));
        let cfg = read_json_object(&shader_config_path(dir.path()))?.expect("config");
        assert_eq!(cfg.get("modEnabled").and_then(Value::as_bool), Some(true));
        assert_eq!(cfg.get("sunShadowsEnabled").and_then(Value::as_bool), Some(false));
        assert_eq!(cfg.get("uiLanguage").and_then(Value::as_str), Some("SPANISH"));
        assert_eq!(cfg.get("lodDistanceChunks").and_then(Value::as_i64), Some(256));
        assert_eq!(read_profile_shadows(dir.path(), PACK_DEFAULT), Some(false));

        apply_preset(dir.path(), ShaderPreset::High)?;
        assert_eq!(read_state(dir.path()), ShaderState::Preset(ShaderPreset::High));
        let sel = read_json_object(&selection_path(dir.path()))?.expect("selection");
        assert_eq!(sel.get("pack").and_then(Value::as_str), Some(PACK_WILD));
        assert_eq!(sel.get("keepPackDefaults").and_then(Value::as_bool), Some(true));

        apply_preset(dir.path(), ShaderPreset::Vanilla)?;
        assert_eq!(read_state(dir.path()), ShaderState::Preset(ShaderPreset::Vanilla));
        let cfg = read_json_object(&shader_config_path(dir.path()))?.expect("config");
        assert_eq!(cfg.get("modEnabled").and_then(Value::as_bool), Some(false));
        assert_eq!(cfg.get("uiLanguage").and_then(Value::as_str), Some("SPANISH"));
        Ok(())
    }

    #[test]
    fn default_pack_with_shadows_enabled_reads_as_custom() -> Result<()> {
        let dir = tempfile::tempdir()?;
        write_json_atomic(
            &shader_config_path(dir.path()),
            &json!({ "modEnabled": true, "sunShadowsEnabled": true }),
        )?;
        write_json_atomic(
            &selection_path(dir.path()),
            &json!({ "pack": PACK_DEFAULT }),
        )?;
        assert_eq!(
            read_state(dir.path()),
            ShaderState::Custom("Dreamsborne-Default".to_owned())
        );
        Ok(())
    }
}
