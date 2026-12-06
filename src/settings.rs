use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::Path,
};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

const FILE: &str = "settings.json";
pub const MIN_RAM_GB: u32 = 2;
pub const MAX_RAM_GB: u32 = 16;
pub const RAM_PRESETS_GB: &[u32] = &[4, 6, 8, 10, 12];

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Es,
    En,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Settings {
    #[serde(default)]
    pub language: Language,
    #[serde(default = "default_ram_gb")]
    pub memory_gb: u32,
    #[serde(default)]
    pub optional_mods: BTreeMap<String, bool>,
}

const fn default_ram_gb() -> u32 {
    4
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::Es,
            memory_gb: default_ram_gb(),
            optional_mods: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn load(root: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(root.join(FILE)) else {
            return Self::default();
        };
        let mut parsed: Self = serde_json::from_str(&raw).unwrap_or_default();
        parsed.memory_gb = parsed.memory_gb.clamp(MIN_RAM_GB, MAX_RAM_GB);
        parsed
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let mut sanitized = self.clone();
        sanitized.memory_gb = sanitized.memory_gb.clamp(MIN_RAM_GB, MAX_RAM_GB);
        let bytes = serde_json::to_vec_pretty(&sanitized)?;
        let mut file = NamedTempFile::new_in(root)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        file.persist(root.join(FILE))?;
        Ok(())
    }

    pub fn is_optional_enabled(&self, id: &str, default_enabled: bool) -> bool {
        self.optional_mods
            .get(id)
            .copied()
            .unwrap_or(default_enabled)
    }

    pub fn set_optional_enabled(&mut self, id: &str, enabled: bool) {
        self.optional_mods.insert(id.to_owned(), enabled);
    }

    pub fn jvm_min_memory(&self) -> String {
        let min = (self.memory_gb / 2).clamp(1, 2);
        format!("{min}G")
    }

    pub fn jvm_max_memory(&self) -> String {
        format!("{}G", self.memory_gb.clamp(MIN_RAM_GB, MAX_RAM_GB))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_memory_and_tracks_optional_mod_overrides() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut settings = Settings::default();
        assert_eq!(settings.jvm_min_memory(), "2G");
        assert_eq!(settings.jvm_max_memory(), "4G");
        assert!(!settings.is_optional_enabled("flashback", false));
        assert!(settings.is_optional_enabled("shaders", true));

        settings.memory_gb = 99;
        settings.set_optional_enabled("flashback", true);
        settings.language = Language::En;
        settings.save(dir.path())?;

        let loaded = Settings::load(dir.path());
        assert_eq!(loaded.memory_gb, MAX_RAM_GB);
        assert_eq!(loaded.language, Language::En);
        assert!(loaded.is_optional_enabled("flashback", false));
        Ok(())
    }
}
