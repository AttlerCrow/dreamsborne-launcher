//! Build-time release channel configuration (`release` by default, `dev` with `--features dev`).
//!
//! Isolates the development/staging launcher from the public release build so both can coexist
//! (and even run simultaneously) without sharing locks, `settings.json`, `installed-pack` revision
//! markers, or managed Minecraft instances, and without bundling dev URLs/UI in public releases.

#[cfg(not(feature = "dev"))]
pub const IS_DEV: bool = false;
#[cfg(feature = "dev")]
pub const IS_DEV: bool = true;

#[cfg(not(feature = "dev"))]
pub const APP_TITLE: &str = "Dreamsborne Launcher";
#[cfg(feature = "dev")]
pub const APP_TITLE: &str = "Dreamsborne Launcher [DEV]";

#[cfg(not(feature = "dev"))]
pub const DEFAULT_INSTANCE_ID: &str = "Dreamsborne-SMP";
#[cfg(feature = "dev")]
pub const DEFAULT_INSTANCE_ID: &str = "Dreamsborne-Dev";

#[cfg(not(feature = "dev"))]
pub const INSTANCE_DISPLAY_NAME: &str = "Dreamsborne SMP";
#[cfg(feature = "dev")]
pub const INSTANCE_DISPLAY_NAME: &str = "Dreamsborne SMP [DEV]";

#[cfg(not(feature = "dev"))]
pub const OFFICIAL_PROFILE_KEY: &str = "dreamsborne-smp";
#[cfg(feature = "dev")]
pub const OFFICIAL_PROFILE_KEY: &str = "dreamsborne-dev";

#[cfg(not(feature = "dev"))]
pub const DATA_DIR_NAME: &str = "Dreamsborne SMP Launcher";
#[cfg(feature = "dev")]
pub const DATA_DIR_NAME: &str = "Dreamsborne SMP Launcher Dev";

#[cfg(not(feature = "dev"))]
pub const DATA_DIR_NAME_UNIX: &str = "dreamsborne-smp-launcher";
#[cfg(feature = "dev")]
pub const DATA_DIR_NAME_UNIX: &str = "dreamsborne-smp-launcher-dev";

#[cfg(not(feature = "dev"))]
pub const PACK_MANIFEST_FALLBACK_PATH: &str = "download/pack/pack.json";
#[cfg(feature = "dev")]
pub const PACK_MANIFEST_FALLBACK_PATH: &str = "download/pack-dev/pack-dev.json";

#[cfg(not(feature = "dev"))]
pub const ALREADY_RUNNING_MESSAGE: &str = "Dreamsborne Launcher ya está abierto";
#[cfg(feature = "dev")]
pub const ALREADY_RUNNING_MESSAGE: &str = "Dreamsborne Launcher [DEV] ya está abierto";

#[cfg(not(feature = "dev"))]
pub const VERSION_LABEL: &str = concat!("v", env!("CARGO_PKG_VERSION"));
#[cfg(feature = "dev")]
pub const VERSION_LABEL: &str = concat!("v", env!("CARGO_PKG_VERSION"), "-dev");

/// Returns `true` when runtime environment variable overrides (`DREAMSBORNE_PACK_MANIFEST_URL`,
/// `DREAMSBORNE_DATA_DIR`, etc.) and unsigned `dev-pack.json` are permitted.
pub const fn allow_runtime_overrides() -> bool {
    cfg!(any(debug_assertions, feature = "dev"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "dev")]
    const _: () = {
        assert!(IS_DEV);
        assert!(allow_runtime_overrides());
    };

    #[cfg(not(feature = "dev"))]
    const _: () = {
        assert!(!IS_DEV);
    };

    #[test]
    fn channel_identifiers_match_active_feature() {
        if cfg!(feature = "dev") {
            assert_eq!(DEFAULT_INSTANCE_ID, "Dreamsborne-Dev");
            assert_eq!(OFFICIAL_PROFILE_KEY, "dreamsborne-dev");
            assert_eq!(DATA_DIR_NAME, "Dreamsborne SMP Launcher Dev");
            assert_eq!(DATA_DIR_NAME_UNIX, "dreamsborne-smp-launcher-dev");
            assert!(PACK_MANIFEST_FALLBACK_PATH.ends_with("pack-dev.json"));
            assert!(VERSION_LABEL.ends_with("-dev"));
        } else {
            assert_eq!(DEFAULT_INSTANCE_ID, "Dreamsborne-SMP");
            assert_eq!(OFFICIAL_PROFILE_KEY, "dreamsborne-smp");
            assert_eq!(DATA_DIR_NAME, "Dreamsborne SMP Launcher");
            assert_eq!(DATA_DIR_NAME_UNIX, "dreamsborne-smp-launcher");
            assert!(PACK_MANIFEST_FALLBACK_PATH.ends_with("pack.json"));
            assert!(!VERSION_LABEL.ends_with("-dev"));
        }
    }
}
