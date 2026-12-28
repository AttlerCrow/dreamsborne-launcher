use std::{
    borrow::Cow,
    fs::File,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::Result;
use gpui::{
    App, AssetSource, Context, Div, FontWeight, ObjectFit, PathPromptOptions, Render, SharedString,
    Stateful, StyledImage, Window, div, img, linear_color_stop, linear_gradient, prelude::*, px,
    relative, rgb, rgba,
};

use crate::{
    bridge::{self, DetectedLaunchers},
    files::Unreachable,
    game::{self, LaunchOutcome, Progress, SyncMode},
    pack::{ModEntry, Pack},
    prism::PRISM_DOWNLOAD_URL,
    settings::{Language, LauncherKind, PackEdition, RAM_PRESETS_GB, Settings},
    shaders::{self, ShaderPreset, ShaderState},
    status::{self, ServerStatus},
    update::{self, ReadyUpdate},
};

// Sleek flat-pixel dark-graphite game launcher palette (hairline 1px highlights & dividers).
const BG_DEEP: u32 = 0x141414;
const BG_MAIN: u32 = 0x1c1c1c;
const BG_BAR: u32 = 0x242424;
const BG_PANEL: u32 = 0x292929;
const BG_HOVER: u32 = 0x343434;
const BG_ACTIVE_ROW: u32 = 0x313131;

/// Opacity of the panels that sit over the Play page background.
const PANEL_ALPHA: u32 = 0xe0;

const PIXEL_OUTLINE: u32 = 0x101010;
const HAIRLINE_TOP: u32 = 0x3a3a3a;
const HAIRLINE_HOVER: u32 = 0x565656;

const STONE_FACE: u32 = 0x2c2c2c;
const STONE_FACE_HOVER: u32 = 0x393939;
const STONE_TOP: u32 = 0x3e3e3e;
const STONE_BOTTOM: u32 = 0x161616;

const GREEN_FACE: u32 = 0x3c8527;
const GREEN_FACE_HOVER: u32 = 0x489e30;
const GREEN_TOP: u32 = 0x62c249;
const GREEN_BOTTOM: u32 = 0x215215;
const GREEN_BORDER_HOVER: u32 = 0x86e06e;

const RED_FACE: u32 = 0x6b2525;
const RED_FACE_HOVER: u32 = 0x852d2d;
const RED_TOP: u32 = 0x9c3c3c;
const RED_BOTTOM: u32 = 0x381212;
const RED_BORDER_HOVER: u32 = 0xd96666;

const TEXT: u32 = 0xf2f2f2;
const GREEN_TEXT_SHADOW: u32 = 0x193f0f;
const MUTED: u32 = 0xa8a8a8;
const SUBTLE: u32 = 0x737373;

const ONLINE_DOT: u32 = 0x52cc4b;
const WARN: u32 = 0xe0a538;
const ERROR: u32 = 0xe35b5b;

#[cfg(windows)]
const UI_FONT: &str = "Segoe UI";
#[cfg(target_os = "macos")]
const UI_FONT: &str = ".AppleSystemUIFont";
#[cfg(all(unix, not(target_os = "macos")))]
const UI_FONT: &str = "sans-serif";

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes: Option<&'static [u8]> = match path {
            "logo.png" => Some(include_bytes!("../assets/logo.png")),
            "icons/prism.png" => Some(include_bytes!("../assets/icons/prism.png")),
            "icons/official.png" => Some(include_bytes!("../assets/icons/official.png")),
            "icons/curseforge.png" => Some(include_bytes!("../assets/icons/curseforge.png")),
            "icons/smp.png" => Some(include_bytes!("../assets/icons/smp.png")),
            "icons/rpg.png" => Some(include_bytes!("../assets/icons/rpg.png")),
            "icons/play.png" => Some(include_bytes!("../assets/icons/play.png")),
            "icons/mods.png" => Some(include_bytes!("../assets/icons/mods.png")),
            "icons/news.png" => Some(include_bytes!("../assets/icons/news.png")),
            "icons/settings.png" => Some(include_bytes!("../assets/icons/settings.png")),
            "icons/folder.png" => Some(include_bytes!("../assets/icons/folder.png")),
            "icons/sync.png" => Some(include_bytes!("../assets/icons/sync.png")),
            "icons/trash.png" => Some(include_bytes!("../assets/icons/trash.png")),
            _ => None,
        };
        Ok(bytes.map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(vec![
            "logo.png".into(),
            "icons/prism.png".into(),
            "icons/official.png".into(),
            "icons/curseforge.png".into(),
            "icons/smp.png".into(),
            "icons/rpg.png".into(),
            "icons/play.png".into(),
            "icons/mods.png".into(),
            "icons/news.png".into(),
            "icons/settings.png".into(),
            "icons/folder.png".into(),
            "icons/sync.png".into(),
            "icons/trash.png".into(),
        ])
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Play,
    Mods,
    News,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ButtonTone {
    Stone,
    Green,
    Danger,
}

#[derive(Default)]
enum Session {
    #[default]
    Idle,
    Working(String, Option<f32>),
    Launching(Instant),
    Running,
    Notice(String),
    Failed(String),
}

enum Updates {
    Off,
    Checking,
    Current,
    Ready(ReadyUpdate),
    Applying,
    /// The server did not answer and no newer version is known: playing stays allowed.
    Unreachable(String),
    Failed(String),
}

enum PingState {
    Checking,
    Online(ServerStatus),
    Offline,
}

pub struct Launcher {
    root: PathBuf,
    custom_banner: Option<PathBuf>,
    background: Option<PathBuf>,
    pack: Option<Pack>,
    settings: Settings,
    detected: DetectedLaunchers,
    instance_lock: Arc<Mutex<Option<File>>>,
    page: Page,
    session: Session,
    updates: Updates,
    ping: PingState,
    refreshing_pack: bool,
    pack_unreachable: Option<String>,
    confirm_uninstall: bool,
    shader_state: ShaderState,
    pending_shader_preset: Option<ShaderPreset>,
}

impl Launcher {
    pub fn new(
        root: PathBuf,
        pack: Option<Pack>,
        settings: Settings,
        instance_lock: Arc<Mutex<Option<File>>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let detected = DetectedLaunchers::detect(&settings);
        let custom_banner = find_custom_banner(&root);
        let shader_state = game::minecraft_dir(&root, &settings, &detected)
            .map(|dir| shaders::read_state(&dir))
            .unwrap_or(ShaderState::Preset(ShaderPreset::Vanilla));
        let mut launcher = Self {
            root,
            custom_banner,
            background: None,
            pack,
            settings,
            detected,
            instance_lock,
            page: Page::Play,
            session: Session::Idle,
            updates: Updates::Off,
            ping: PingState::Checking,
            refreshing_pack: false,
            pack_unreachable: None,
            confirm_uninstall: false,
            shader_state,
            pending_shader_preset: None,
        };

        if update::enabled() {
            launcher.check_updates(cx);
        }
        launcher.load_background(cx);
        if Pack::updates_enabled() {
            launcher.refresh_pack(cx);
        }
        if game::is_game_running(&launcher.root, &launcher.settings, &launcher.detected) {
            launcher.session = Session::Running;
        }
        launcher.refresh_ping(cx);
        launcher.start_game_watcher(cx);
        launcher
    }

    fn start_game_watcher(&self, cx: &mut Context<Self>) {
        const LAUNCH_GRACE: Duration = Duration::from_secs(30);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                executor.timer(Duration::from_millis(750)).await;
                let check = this.update(cx, |view, _| {
                    game::game_lock_path(&view.root, &view.settings, &view.detected)
                });
                let Ok(lock_path) = check else {
                    return;
                };
                let running = lock_path
                    .as_deref()
                    .is_some_and(game::is_game_lock_held);
                let updated = this.update(cx, |view, cx| {
                    let changed = match &view.session {
                        Session::Working(..) => false,
                        Session::Running if !running => {
                            view.session = Session::Idle;
                            view.refresh_shader_state();
                            true
                        }
                        Session::Launching(_) if running => {
                            view.session = Session::Running;
                            true
                        }
                        Session::Launching(since) if since.elapsed() >= LAUNCH_GRACE => {
                            view.session = Session::Idle;
                            true
                        }
                        Session::Idle | Session::Notice(_) | Session::Failed(_) if running => {
                            view.session = Session::Running;
                            true
                        }
                        _ => false,
                    };
                    if changed {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn lang(&self) -> Language {
        self.settings.language
    }

    fn t<'a>(&self, es: &'a str, en: &'a str) -> &'a str {
        match self.lang() {
            Language::Es => es,
            Language::En => en,
        }
    }

    fn active_launcher(&self) -> Option<LauncherKind> {
        self.detected.active_kind(self.settings.preferred_launcher)
    }

    fn busy(&self) -> bool {
        matches!(
            self.session,
            Session::Working(..) | Session::Launching(_) | Session::Running
        ) || matches!(self.updates, Updates::Applying)
    }

    fn syncing(&self) -> bool {
        matches!(self.session, Session::Working(..)) || matches!(self.updates, Updates::Applying)
    }

    fn game_active(&self) -> bool {
        matches!(self.session, Session::Launching(_) | Session::Running)
    }

    fn save_settings(&mut self) {
        if let Err(error) = self.settings.save(&self.root) {
            self.session = Session::Failed(format!(
                "{}: {error}",
                self.t("No se pudieron guardar los ajustes", "Could not save settings")
            ));
        }
    }

    fn refresh_shader_state(&mut self) {
        if let Some(pending) = self.pending_shader_preset {
            self.shader_state = ShaderState::Preset(pending);
            return;
        }
        self.shader_state = game::minecraft_dir(&self.root, &self.settings, &self.detected)
            .map(|dir| shaders::read_state(&dir))
            .unwrap_or(ShaderState::Preset(ShaderPreset::Vanilla));
    }

    fn select_edition(&mut self, edition: PackEdition, cx: &mut Context<Self>) {
        if self.syncing() {
            return;
        }
        let changed = self.settings.edition != edition;
        self.settings.edition = edition;
        if changed {
            let _ = self.settings.save(&self.root);
            if !self.game_active() {
                self.session = Session::Notice(match (edition, self.lang()) {
                    (PackEdition::Lite, Language::Es) => {
                        "Dreamsborne SMP Lite · Sin Dreams Shader (se aplicará al iniciar)"
                            .to_owned()
                    }
                    (PackEdition::Lite, Language::En) => {
                        "Dreamsborne SMP Lite · No Dreams Shader (applies on launch)".to_owned()
                    }
                    (PackEdition::Full, Language::Es) => {
                        "Dreamsborne SMP · Con Dreams Shader opcional".to_owned()
                    }
                    (PackEdition::Full, Language::En) => {
                        "Dreamsborne SMP · With optional Dreams Shader".to_owned()
                    }
                });
            }
        }
        self.refresh_ping(cx);
        self.go(Page::Play, cx);
    }

    fn select_shader_preset(&mut self, preset: ShaderPreset, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let existing_mc = game::minecraft_dir(&self.root, &self.settings, &self.detected)
            .filter(|dir| dir.is_dir());
        let preset_name = self.shader_preset_summary(preset);
        if let Some(mc_dir) = existing_mc {
            match shaders::apply_preset(&mc_dir, preset) {
                Ok(()) => {
                    self.pending_shader_preset = None;
                    self.shader_state = shaders::read_state(&mc_dir);
                    self.session = Session::Notice(match self.lang() {
                        Language::Es => format!("Shaders: {preset_name}"),
                        Language::En => format!("Shaders: {preset_name}"),
                    });
                }
                Err(error) => {
                    self.session = Session::Failed(format!("{error:#}"));
                }
            }
        } else {
            self.pending_shader_preset = Some(preset);
            self.shader_state = ShaderState::Preset(preset);
            self.session = Session::Notice(match self.lang() {
                Language::Es => format!("Shaders: {preset_name} · se aplicará al iniciar"),
                Language::En => format!("Shaders: {preset_name} · will apply on launch"),
            });
        }
        cx.notify();
    }

    fn shader_preset_label(&self, preset: ShaderPreset) -> &'static str {
        match preset {
            ShaderPreset::Vanilla => "Vanilla",
            ShaderPreset::Low => self.t("Bajo · Default", "Low · Default"),
            ShaderPreset::High => self.t("Alto · Wild", "High · Wild"),
        }
    }

    fn shader_preset_summary(&self, preset: ShaderPreset) -> &'static str {
        match preset {
            ShaderPreset::Vanilla => self.t("Sin shaders · Máximo FPS", "No shaders · Max FPS"),
            ShaderPreset::Low => self.t(
                "Dreamsborne-Default sin sombras",
                "Dreamsborne-Default without shadows",
            ),
            ShaderPreset::High => self.t(
                "Dreamsborne-Wild con sombras",
                "Dreamsborne-Wild with shadows",
            ),
        }
    }

    fn redetect_launchers(&mut self, cx: &mut Context<Self>) {
        self.detected = DetectedLaunchers::detect(&self.settings);
        self.custom_banner = find_custom_banner(&self.root);
        self.refresh_shader_state();
        let count = self.detected.installed_count();
        self.session = if let Some(active) = self.active_launcher() {
            Session::Notice(match self.lang() {
                Language::Es => {
                    format!("{count} launcher(s) detectado(s) · Activo: {}", active.name())
                }
                Language::En => format!("{count} launcher(s) detected · Active: {}", active.name()),
            })
        } else {
            Session::Failed(
                self.t(
                    "No se encontró Prism, Minecraft Launcher ni CurseForge en este equipo",
                    "Prism, Minecraft Launcher, and CurseForge were not found on this machine",
                )
                .into(),
            )
        };
        cx.notify();
    }

    fn browse_prism_executable(&mut self, cx: &mut Context<Self>) {
        let prompt_text = self
            .t(
                "Selecciona prismlauncher.exe (en cualquier disco)",
                "Select prismlauncher.exe (on any drive)",
            )
            .to_owned();
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt_text.into()),
        });
        cx.spawn(async move |entity, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(picked) = paths.into_iter().next() else {
                return;
            };
            let _ = entity.update(cx, |this, cx| {
                let Some(exe) = crate::prism::normalize_manual_prism_path(&picked) else {
                    this.session = Session::Failed(
                        this.t(
                            "El archivo elegido no es prismlauncher.exe",
                            "The selected file is not prismlauncher.exe",
                        )
                        .into(),
                    );
                    cx.notify();
                    return;
                };
                this.settings.prism_exe = Some(exe.display().to_string());
                this.settings.preferred_launcher = Some(LauncherKind::Prism);
                this.save_settings();
                this.detected = DetectedLaunchers::detect(&this.settings);
                this.session = Session::Notice(match this.lang() {
                    Language::Es => format!("Prism Launcher vinculado: {}", exe.display()),
                    Language::En => format!("Prism Launcher linked: {}", exe.display()),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn browse_prism_data_dir(&mut self, cx: &mut Context<Self>) {
        let prompt_text = self
            .t(
                "Selecciona la carpeta de datos de Prism (donde está instances/)",
                "Select Prism data folder (containing instances/)",
            )
            .to_owned();
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt_text.into()),
        });
        cx.spawn(async move |entity, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(picked) = paths.into_iter().next() else {
                return;
            };
            let _ = entity.update(cx, |this, cx| {
                let normalized = crate::prism::normalize_prism_data_dir(&picked);
                this.settings.prism_data_dir = Some(normalized.display().to_string());
                this.settings.preferred_launcher = Some(LauncherKind::Prism);
                this.save_settings();
                this.detected = DetectedLaunchers::detect(&this.settings);
                this.refresh_shader_state();
                this.session = Session::Notice(match this.lang() {
                    Language::Es => {
                        format!("Carpeta de datos de Prism: {}", normalized.display())
                    }
                    Language::En => format!("Prism data folder: {}", normalized.display()),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn select_launcher(&mut self, kind: LauncherKind, cx: &mut Context<Self>) {
        if !self.detected.is_installed(kind) {
            let _ = open::that_detached(kind.download_url());
            return;
        }
        self.settings.preferred_launcher = Some(kind);
        self.save_settings();
        self.refresh_shader_state();
        self.session = Session::Notice(match self.lang() {
            Language::Es => format!("Puente activo cambiado a {}", kind.name()),
            Language::En => format!("Active bridge switched to {}", kind.name()),
        });
        cx.notify();
    }

    fn open_active_launcher(&mut self, cx: &mut Context<Self>) {
        let Some(kind) = self.active_launcher() else {
            let _ = open::that_detached(PRISM_DOWNLOAD_URL);
            return;
        };
        if let Err(error) = self.detected.open_launcher(kind) {
            self.session = Session::Failed(format!("{error:#}"));
            cx.notify();
        }
    }

    fn refresh_ping(&mut self, cx: &mut Context<Self>) {
        self.ping = PingState::Checking;
        cx.notify();
        let addr = game::effective_server(self.pack.as_ref());
        let work = cx.background_spawn(async move { status::ping(&addr) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| {
                view.ping = match result {
                    Ok(info) => PingState::Online(info),
                    Err(_) => PingState::Offline,
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_pack(&mut self, cx: &mut Context<Self>) {
        if self.refreshing_pack || !Pack::updates_enabled() {
            return;
        }
        self.refreshing_pack = true;
        cx.notify();
        let root = self.root.clone();
        let work = cx.background_spawn(async move { Pack::refresh(&root) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| {
                view.refreshing_pack = false;
                view.pack_unreachable = result
                    .as_ref()
                    .err()
                    .filter(|error| error.is::<Unreachable>())
                    .map(|error| format!("{error:#}"));
                match result {
                    Ok(Some(pack)) => {
                        let server_changed = view.pack.as_ref().and_then(|p| p.server.as_ref())
                            != pack.server.as_ref();
                        let background_changed = view.pack.as_ref().map(|p| &p.background)
                            != Some(&pack.background);
                        view.pack = Some(pack);
                        if server_changed {
                            view.refresh_ping(cx);
                        }
                        if background_changed {
                            view.load_background(cx);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        if view.pack.is_none() {
                            view.session = Session::Failed(format!("{error:#}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Loads the pack background off the UI thread. Without it the page keeps its plain backdrop.
    fn load_background(&mut self, cx: &mut Context<Self>) {
        let Some(pack) = self.pack.clone() else {
            return;
        };
        let root = self.root.clone();
        let wanted = pack.background.clone();
        let work = cx.background_spawn(async move { pack.background_file(&root) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| {
                if view.pack.as_ref().is_some_and(|p| p.background == wanted)
                    && let Ok(background) = result
                {
                    view.background = background;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn play(&mut self, cx: &mut Context<Self>) {
        if matches!(self.updates, Updates::Ready(_)) {
            self.apply_update(cx);
            return;
        }
        if matches!(self.updates, Updates::Checking | Updates::Applying) {
            return;
        }
        if update::enabled() && matches!(self.updates, Updates::Failed(_)) {
            self.check_updates(cx);
            return;
        }
        let Some(active) = self.active_launcher() else {
            let _ = open::that_detached(PRISM_DOWNLOAD_URL);
            return;
        };
        if self.busy() {
            return;
        }
        let settings = self.settings.clone();
        let root = self.root.clone();
        let pending_shader = self.pending_shader_preset;
        self.session = Session::Working(
            match self.lang() {
                Language::Es => format!("Preparando instancia en {}…", active.name()),
                Language::En => format!("Preparing instance in {}…", active.name()),
            },
            None,
        );
        cx.notify();

        let latest = Arc::new(Mutex::new(None));
        let send = latest.clone();
        let work = cx.background_spawn(async move {
            game::play_via_bridge(
                &root,
                &settings,
                pending_shader,
                Arc::new(move |event| {
                    if let Ok(mut value) = send.lock() {
                        *value = Some(event);
                    }
                }),
            )
        });

        let executor = cx.background_executor().clone();
        let (finished, done) = async_channel::bounded(1);
        cx.spawn(async move |_, _| {
            let _ = finished.send(work.await).await;
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                if let Ok(mut progress) = latest.lock()
                    && let Some(Progress::Working(text, amount)) = progress.take()
                    && this
                        .update(cx, |view, cx| {
                            view.session = Session::Working(text, amount);
                            cx.notify();
                        })
                        .is_err()
                {
                    return;
                }
                let result = match done.try_recv() {
                    Ok(result) => result,
                    Err(async_channel::TryRecvError::Closed) => {
                        Err(anyhow::anyhow!("El inicio de la instancia se interrumpió"))
                    }
                    Err(async_channel::TryRecvError::Empty) => {
                        executor.timer(Duration::from_millis(100)).await;
                        continue;
                    }
                };
                let _ = this.update(cx, |view, cx| {
                    view.session = match result {
                        Ok((detected, outcome, pack)) => {
                            view.detected = detected;
                            view.pending_shader_preset = None;
                            view.refresh_shader_state();
                            if let Some(pack) = pack {
                                view.pack = Some(pack);
                            }
                            match outcome {
                                LaunchOutcome::DirectLaunched => {
                                    Session::Launching(Instant::now())
                                }
                                LaunchOutcome::NeedsPrismAccount(instances_dir) => {
                                    Session::Notice(match view.lang() {
                                        Language::Es => format!(
                                            "Instancia creada en {} · inicia sesión con Microsoft en Prism y pulsa Jugar",
                                            instances_dir.display()
                                        ),
                                        Language::En => format!(
                                            "Instance created in {} · sign in to Microsoft in Prism and click Play",
                                            instances_dir.display()
                                        ),
                                    })
                                }
                                LaunchOutcome::OpenedLauncher(kind) => Session::Notice(
                                    match view.lang() {
                                        Language::Es => format!(
                                            "{} listo en {} · pulsa Jugar allí",
                                            crate::channel::INSTANCE_DISPLAY_NAME,
                                            kind.name()
                                        ),
                                        Language::En => format!(
                                            "{} synced in {} · click Play there",
                                            crate::channel::INSTANCE_DISPLAY_NAME,
                                            kind.name()
                                        ),
                                    },
                                ),
                            }
                        }
                        Err(error) => Session::Failed(format!("{error:#}")),
                    };
                    cx.notify();
                });
                return;
            }
        })
        .detach();
    }

    fn sync_only(&mut self, force_repair: bool, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if update::enabled() && !matches!(self.updates, Updates::Applying | Updates::Ready(_)) {
            self.check_updates(cx);
        }
        self.refresh_ping(cx);

        let root = self.root.clone();
        let settings = self.settings.clone();
        let pending_shader = self.pending_shader_preset;
        self.session = Session::Working(
            if force_repair {
                self.t(
                    "Verificando y reparando instancia…",
                    "Verifying and repairing instance…",
                )
            } else {
                self.t("Actualizando instancia…", "Updating instance…")
            }
            .into(),
            None,
        );
        cx.notify();

        let latest = Arc::new(Mutex::new(None));
        let send = latest.clone();
        let work = cx.background_spawn(async move {
            game::sync_instance(
                &root,
                &settings,
                if force_repair {
                    SyncMode::Repair
                } else {
                    SyncMode::Update
                },
                pending_shader,
                Arc::new(move |event| {
                    if let Ok(mut value) = send.lock() {
                        *value = Some(event);
                    }
                }),
            )
        });

        let executor = cx.background_executor().clone();
        let (finished, done) = async_channel::bounded(1);
        cx.spawn(async move |_, _| {
            let _ = finished.send(work.await).await;
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                if let Ok(mut progress) = latest.lock()
                    && let Some(Progress::Working(text, amount)) = progress.take()
                    && this
                        .update(cx, |view, cx| {
                            view.session = Session::Working(text, amount);
                            cx.notify();
                        })
                        .is_err()
                {
                    return;
                }
                let result = match done.try_recv() {
                    Ok(result) => result,
                    Err(async_channel::TryRecvError::Closed) => {
                        Err(anyhow::anyhow!("La sincronización se interrumpió"))
                    }
                    Err(async_channel::TryRecvError::Empty) => {
                        executor.timer(Duration::from_millis(100)).await;
                        continue;
                    }
                };
                let _ = this.update(cx, |view, cx| {
                    view.session = match result {
                        Ok((detected, kind, pack)) => {
                            view.detected = detected;
                            view.pending_shader_preset = None;
                            view.refresh_shader_state();
                            view.pack_unreachable = None;
                            let notice = match pack {
                                Some(p) => {
                                    let rev = p.revision;
                                    view.pack = Some(p);
                                    match view.lang() {
                                        Language::Es => format!(
                                            "Instancia actualizada en {} (rev. {rev})",
                                            kind.name()
                                        ),
                                        Language::En => format!(
                                            "Instance updated in {} (rev. {rev})",
                                            kind.name()
                                        ),
                                    }
                                }
                                None => match view.lang() {
                                    Language::Es => {
                                        format!("Instancia sincronizada en {}", kind.name())
                                    }
                                    Language::En => {
                                        format!("Instance synced in {}", kind.name())
                                    }
                                },
                            };
                            Session::Notice(notice)
                        }
                        Err(error) => Session::Failed(format!("{error:#}")),
                    };
                    cx.notify();
                });
                return;
            }
        })
        .detach();
    }

    fn uninstall_launcher(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.confirm_uninstall = false;
        let root = self.root.clone();
        let settings = self.settings.clone();
        let detected = DetectedLaunchers::detect(&settings);
        let lock = self.instance_lock.clone();

        self.session = Session::Working(
            self.t(
                "Limpiando instancias y desinstalando Dreamsborne…",
                "Cleaning instances and uninstalling Dreamsborne…",
            )
            .into(),
            None,
        );
        cx.notify();

        let work = cx.background_spawn(async move {
            bridge::uninstall_everything(&root, &settings, &detected)?;
            if let Ok(mut guard) = lock.lock() {
                *guard = None;
            }
            bridge::schedule_self_delete(&root)?;
            Ok::<(), anyhow::Error>(())
        });

        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| match result {
                Ok(()) => cx.quit(),
                Err(error) => {
                    view.session = Session::Failed(format!("{error:#}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.updates = Updates::Checking;
        cx.notify();
        let root = self.root.clone();
        let work = cx.background_spawn(async move { update::check(&root) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| {
                view.updates = match result {
                    Ok(Some(update)) => Updates::Ready(update),
                    Ok(None) => Updates::Current,
                    Err(error) if error.is::<Unreachable>() => {
                        Updates::Unreachable(format!("{error:#}"))
                    }
                    Err(error) => Updates::Failed(format!("{error:#}")),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_update(&mut self, cx: &mut Context<Self>) {
        if self.busy() || !matches!(self.updates, Updates::Ready(_)) {
            return;
        }
        let Updates::Ready(update) = std::mem::replace(&mut self.updates, Updates::Applying) else {
            return;
        };
        cx.notify();
        let work = cx.background_spawn(async move { update.restart() });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| match result {
                Ok(()) => cx.quit(),
                Err(error) => {
                    view.updates = Updates::Failed(format!("{error:#}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn show_instance_folder(&mut self, cx: &mut Context<Self>) {
        let target = game::instance_folder(&self.root, &self.settings, &self.detected)
            .filter(|p| p.exists())
            .unwrap_or_else(|| self.root.clone());
        if let Err(error) = open::that_detached(&target) {
            self.session = Session::Failed(format!(
                "{}: {error}",
                self.t("No se pudo abrir la carpeta", "Could not open folder")
            ));
            cx.notify();
        }
    }

    fn open_latest_log(&mut self, cx: &mut Context<Self>) {
        let Some(log) = game::latest_log_path(&self.root, &self.settings, &self.detected) else {
            self.session = Session::Failed(
                self.t(
                    "No se encontró ningún launcher compatible",
                    "No compatible launcher detected",
                )
                .into(),
            );
            cx.notify();
            return;
        };
        if !log.exists() {
            self.session = Session::Notice(
                self.t(
                    "Aún no existe latest.log (inicia la instancia primero)",
                    "latest.log does not exist yet (launch the instance first)",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        if let Err(error) = open::that_detached(&log) {
            self.session = Session::Failed(format!(
                "{}: {error}",
                self.t("No se pudo abrir el log", "Could not open log")
            ));
            cx.notify();
        }
    }
}

fn find_custom_banner(root: &std::path::Path) -> Option<PathBuf> {
    let mut candidates = vec![root.join("banner.png"), root.join("banner.jpg")];
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        candidates.push(parent.join("banner.png"));
        candidates.push(parent.join("banner.jpg"));
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn pixel_icon(asset: &'static str, size_px: f32) -> gpui::Img {
    img(asset)
        .size(px(size_px))
        .object_fit(ObjectFit::Contain)
        .flex_none()
}

fn pixel_dot(color: u32) -> Div {
    div()
        .size(px(9.))
        .border_1()
        .border_color(rgb(PIXEL_OUTLINE))
        .bg(rgb(color))
}

fn pixel_badge(text: &'static str, bg_color: u32) -> Div {
    div()
        .px_2()
        .py(px(1.))
        .border_1()
        .border_color(rgb(PIXEL_OUTLINE))
        .bg(rgb(bg_color))
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(TEXT))
        .child(text)
}

fn pixel_panel() -> Div {
    div()
        .border_1()
        .border_color(rgb(PIXEL_OUTLINE))
        .bg(rgb(BG_PANEL))
        .child(div().h(px(1.)).w_full().bg(rgb(HAIRLINE_TOP)))
}

fn pixel_box_body() -> Div {
    div().p_4().flex().flex_col()
}

fn label(value: impl Into<SharedString>, color: u32) -> Div {
    div()
        .text_sm()
        .line_height(px(20.))
        .text_color(rgb(color))
        .child(value.into())
}

fn caption(value: impl Into<SharedString>, color: u32) -> Div {
    div()
        .text_xs()
        .line_height(px(16.))
        .text_color(rgb(color))
        .child(value.into())
}

fn section_title(value: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(18.))
        .line_height(px(24.))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(TEXT))
        .child(value.into())
}

fn shadow_text(
    value: impl Into<SharedString>,
    size_px: f32,
    fg: u32,
    shadow: u32,
    offset_px: f32,
) -> Div {
    let s: SharedString = value.into();
    div()
        .relative()
        .child(
            div()
                .text_size(px(size_px))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(shadow))
                .ml(px(offset_px))
                .mt(px(offset_px))
                .child(s.clone()),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .text_size(px(size_px))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(fg))
                .child(s),
        )
}

/// Sleek minimalist flat-pixel button: crisp 1px outer divider, 1px hairline top highlight,
/// 1px bottom shade, sharp 0px corners, and clean hover lift.
fn pixel_button(
    id: impl Into<gpui::ElementId>,
    text: impl Into<SharedString>,
    tone: ButtonTone,
    icon: Option<&'static str>,
) -> Stateful<Div> {
    let (face, hover_face, top, bottom, hover_border) = match tone {
        ButtonTone::Green => (
            GREEN_FACE,
            GREEN_FACE_HOVER,
            GREEN_TOP,
            GREEN_BOTTOM,
            GREEN_BORDER_HOVER,
        ),
        ButtonTone::Danger => (
            RED_FACE,
            RED_FACE_HOVER,
            RED_TOP,
            RED_BOTTOM,
            RED_BORDER_HOVER,
        ),
        ButtonTone::Stone => (
            STONE_FACE,
            STONE_FACE_HOVER,
            STONE_TOP,
            STONE_BOTTOM,
            HAIRLINE_HOVER,
        ),
    };
    let text_str: SharedString = text.into();

    div()
        .id(id)
        .tab_index(0)
        .cursor_pointer()
        .border_1()
        .border_color(rgb(PIXEL_OUTLINE))
        .bg(rgb(face))
        .hover(move |s| s.bg(rgb(hover_face)).border_color(rgb(hover_border)))
        .focus(|s| s.border_color(rgb(0xd8d8d8)))
        .flex()
        .flex_col()
        .child(div().h(px(1.)).w_full().bg(rgb(top)))
        .child(
            div()
                .px_3()
                .py_1()
                .min_h(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .when_some(icon, |row, asset| row.child(pixel_icon(asset, 15.)))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT))
                        .child(text_str),
                ),
        )
        .child(div().h(px(1.)).w_full().bg(rgb(bottom)))
}

/// Clean signature emerald PLAY button: crisp 1px pixel outline, 2px top highlight,
/// 3px bottom bevel shadow, crisp drop-shadow text, and calm emerald hover lift.
fn pixel_play_button(
    id: &'static str,
    text: impl Into<SharedString>,
    enabled: bool,
) -> Stateful<Div> {
    let text: SharedString = text.into();
    if enabled {
        div()
            .id(id)
            .tab_index(0)
            .cursor_pointer()
            .min_w(px(248.))
            .border_1()
            .border_color(rgb(PIXEL_OUTLINE))
            .bg(rgb(GREEN_FACE))
            .hover(|s| {
                s.bg(rgb(GREEN_FACE_HOVER))
                    .border_color(rgb(GREEN_BORDER_HOVER))
            })
            .focus(|s| s.border_color(rgb(0xffffff)))
            .flex()
            .flex_col()
            .child(div().h(px(2.)).w_full().bg(rgb(GREEN_TOP)))
            .child(
                div()
                    .h(px(45.))
                    .px_6()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(shadow_text(text, 18., 0xffffff, GREEN_TEXT_SHADOW, 1.)),
            )
            .child(div().h(px(3.)).w_full().bg(rgb(GREEN_BOTTOM)))
    } else {
        div()
            .id(id)
            .min_w(px(248.))
            .border_1()
            .border_color(rgb(PIXEL_OUTLINE))
            .bg(rgb(0x2a2a2a))
            .flex()
            .flex_col()
            .child(div().h(px(1.)).w_full().bg(rgb(HAIRLINE_TOP)))
            .child(
                div()
                    .h(px(47.))
                    .px_6()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(14.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(SUBTLE))
                    .child(text),
            )
            .child(div().h(px(2.)).w_full().bg(rgb(0x181818)))
    }
}

fn nav_row(
    id: &'static str,
    icon_asset: &'static str,
    text: &'static str,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .w_full()
        .h(px(42.))
        .pr_3()
        .bg(rgb(if active { BG_ACTIVE_ROW } else { BG_BAR }))
        .when(!active, |el| el.hover(|s| s.bg(rgb(BG_HOVER))))
        .flex()
        .items_center()
        .gap_3()
        .child(div().w(px(3.)).h_full().bg(if active {
            rgb(ONLINE_DOT)
        } else {
            rgba(0x00000000)
        }))
        .child(pixel_icon(icon_asset, 18.).when(!active, |icon| icon.opacity(0.7)))
        .child(
            div()
                .text_sm()
                .font_weight(if active {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(rgb(if active { TEXT } else { 0xc8c8c8 }))
                .child(text),
        )
}

/// A server or launcher in the sidebar: icon, name and one line of state.
fn sidebar_row(
    id: &'static str,
    icon_asset: &'static str,
    icon_px: f32,
    title: impl Into<SharedString>,
    state: Div,
) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .px_3()
        .py_3()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .w(px(34.))
                .flex_none()
                .flex()
                .justify_center()
                .child(pixel_icon(icon_asset, icon_px)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_xs()
                        .line_height(px(17.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT))
                        .truncate()
                        .child(title.into()),
                )
                .child(state),
        )
}

fn state_line(dot: u32, text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(pixel_dot(dot).flex_none())
        .child(caption(text, color).min_w_0().truncate())
}

fn divider() -> Div {
    div().h(px(1.)).w_full().flex_none().bg(rgb(HAIRLINE_TOP))
}

fn pixel_switch(id: impl Into<gpui::ElementId>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .tab_index(0)
        .cursor_pointer()
        .flex_none()
        .w(px(44.))
        .h(px(22.))
        .p(px(2.))
        .border_1()
        .border_color(rgb(PIXEL_OUTLINE))
        .bg(rgb(if on { GREEN_FACE } else { BG_DEEP }))
        .hover(|s| s.border_color(rgb(HAIRLINE_HOVER)))
        .focus(|s| s.border_color(rgb(0xd8d8d8)))
        .flex()
        .when(on, |el| el.justify_end())
        .child(
            div()
                .w(px(18.))
                .h_full()
                .bg(rgb(if on { TEXT } else { SUBTLE })),
        )
}

/// Title and explanation on the left, control on the right.
fn setting_row(
    title: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    control: impl IntoElement,
) -> Div {
    div()
        .px_4()
        .py_3()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(label(title, TEXT))
                .child(caption(hint, MUTED)),
        )
        .child(control)
}

fn panel_heading(text: impl Into<SharedString>, detail: impl Into<SharedString>) -> Div {
    div()
        .px_4()
        .py_2()
        .bg(rgb(BG_BAR))
        .border_b_1()
        .border_color(rgb(PIXEL_OUTLINE))
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .text_xs()
                .line_height(px(18.))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(TEXT))
                .child(text.into()),
        )
        .child(caption(detail, MUTED))
}

/// Scrolling body shared by every page but Play.
fn page_body(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .bg(rgb(BG_MAIN))
        .p_5()
        .flex()
        .flex_col()
        .gap_4()
}

fn page_heading(title: impl Into<SharedString>, detail: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(section_title(title))
                .child(caption(detail, MUTED).truncate()),
        )
}

impl Launcher {
    fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.confirm_uninstall = false;
        cx.notify();
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let (ping_text, ping_dot) = match &self.ping {
            PingState::Checking => (self.t("Comprobando…", "Checking…").to_owned(), SUBTLE),
            PingState::Online(info) => (
                format!(
                    "{}/{} {} · {} ms",
                    info.online,
                    info.max,
                    self.t("jugadores", "players"),
                    info.latency_ms
                ),
                ONLINE_DOT,
            ),
            PingState::Offline => (
                self.t("Servidor apagado", "Server offline").to_owned(),
                ERROR,
            ),
        };

        let active = self.active_launcher();
        let (bridge_icon, bridge_title, bridge_dot, bridge_sub) = match active {
            Some(kind) => {
                let exists = self.detected.instance_exists(
                    kind,
                    &self.root,
                    &self.settings.prism_instance,
                );
                let sub = if exists {
                    self.t("Listo · Abrir", "Ready · Open")
                } else {
                    self.t("Detectado · Abrir", "Detected · Open")
                };
                (kind.icon_asset(), kind.name(), ONLINE_DOT, sub)
            }
            None => (
                "icons/prism.png",
                "Prism Launcher",
                WARN,
                self.t("Falta instalarlo", "Not installed yet"),
            ),
        };

        let nav = [
            (
                Page::Play,
                "nav-play",
                "icons/play.png",
                self.t("Jugar", "Play"),
            ),
            (Page::Mods, "nav-mods", "icons/mods.png", "Mods"),
            (
                Page::News,
                "nav-news",
                "icons/news.png",
                self.t("Novedades", "What's new"),
            ),
            (
                Page::Settings,
                "nav-settings",
                "icons/settings.png",
                self.t("Ajustes", "Settings"),
            ),
        ]
        .into_iter()
        .fold(
            div().py_2().flex().flex_col(),
            |col, (page, id, icon, text)| {
                col.child(
                    nav_row(id, icon, text, self.page == page)
                        .on_click(cx.listener(move |this, _, _, cx| this.go(page, cx))),
                )
            },
        );

        let is_lite = self.settings.edition == PackEdition::Lite;
        let syncing = self.syncing();
        let game_active = self.game_active();
        let lite_title = if crate::channel::IS_DEV {
            "Dreamsborne Dev Lite"
        } else {
            "Dreamsborne SMP Lite"
        };
        let edition_tip: Option<String> = if syncing {
            Some(
                self.t(
                    "Espera a que termine la sincronización para cambiar de edición",
                    "Wait for the sync to finish before switching edition",
                )
                .to_owned(),
            )
        } else if game_active {
            Some(
                self.t(
                    "Minecraft está abierto · el cambio se aplicará al cerrarlo y volver a jugar",
                    "Minecraft is running · the switch will apply after you close and relaunch",
                )
                .to_owned(),
            )
        } else {
            None
        };
        let smp_tip = edition_tip.clone();
        let lite_tip = edition_tip;

        div()
            .w(px(214.))
            .flex_none()
            .h_full()
            .bg(rgb(BG_BAR))
            .border_r_2()
            .border_color(rgb(PIXEL_OUTLINE))
            .flex()
            .flex_col()
            .child(
                sidebar_row(
                    "server-smp",
                    "icons/smp.png",
                    34.,
                    crate::channel::INSTANCE_DISPLAY_NAME,
                    state_line(ping_dot, ping_text.clone(), MUTED),
                )
                .border_l(px(3.))
                .border_color(rgb(if !is_lite { GREEN_TOP } else { BG_BAR }))
                .when(!is_lite, |el| el.bg(rgb(BG_ACTIVE_ROW)))
                .when(syncing, |el| el.opacity(0.55))
                .when_some(smp_tip, |el, tip| {
                    el.tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                })
                .when(!syncing, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(rgb(BG_HOVER)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_edition(PackEdition::Full, cx);
                        }))
                }),
            )
            .child(
                sidebar_row(
                    "server-smp-lite",
                    "icons/smp.png",
                    28.,
                    lite_title,
                    caption(
                        self.t("Sin shader · Máx. FPS", "No shaders · Max FPS"),
                        if is_lite { ONLINE_DOT } else { MUTED },
                    ),
                )
                .border_l(px(3.))
                .border_color(rgb(if is_lite { GREEN_TOP } else { BG_BAR }))
                .when(is_lite, |el| el.bg(rgb(BG_ACTIVE_ROW)))
                .when(syncing, |el| el.opacity(0.55))
                .when_some(lite_tip, |el, tip| {
                    el.tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                })
                .when(!syncing, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(rgb(BG_HOVER)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_edition(PackEdition::Lite, cx);
                        }))
                }),
            )
            .child(divider())
            .child(nav)
            .child(div().flex_1())
            .child(
                sidebar_row(
                    "server-rpg",
                    "icons/rpg.png",
                    24.,
                    "Dreamsborne RPG",
                    caption(self.t("Próximamente", "Coming soon"), MUTED),
                )
                .opacity(0.45),
            )
            .child(divider())
            .child(
                sidebar_row(
                    "sidebar-bridge",
                    bridge_icon,
                    26.,
                    bridge_title,
                    state_line(bridge_dot, bridge_sub, MUTED),
                )
                .cursor_pointer()
                .hover(|s| s.bg(rgb(BG_HOVER)))
                .on_click(cx.listener(|this, _, _, cx| this.open_active_launcher(cx))),
            )
            .child(
                div()
                    .h(px(26.))
                    .flex_none()
                    .px_4()
                    .bg(rgb(BG_DEEP))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(caption(
                        crate::channel::VERSION_LABEL,
                        if crate::channel::IS_DEV {
                            0xf5a623
                        } else {
                            SUBTLE
                        },
                    ))
                    .child(caption(
                        format!("{} GB RAM", self.settings.memory_gb),
                        SUBTLE,
                    )),
            )
    }

    /// Top-most notification bar shown ONLY when a newer Launcher version or Modpack revision is available.
    fn top_update_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let pack_needs_update = self
            .pack
            .as_ref()
            .is_some_and(|pack| pack.needs_update(&self.root));

        match &self.updates {
            Updates::Ready(update) => {
                let ver = update.version().to_string();
                let message = format!(
                    "{} v{ver} — {}",
                    self.t(
                        "Nueva versión de Dreamsborne Launcher disponible:",
                        "New Dreamsborne Launcher version available:",
                    ),
                    self.t(
                        "Actualiza antes de jugar.",
                        "Update required before playing.",
                    ),
                );
                let btn_text = format!("{} v{ver}", self.t("Actualizar", "Update"));
                let btn = pixel_button(
                    "top-apply-launcher-update",
                    btn_text,
                    ButtonTone::Green,
                    Some("icons/sync.png"),
                );
                Some(
                    div()
                        .flex_none()
                        .px_5()
                        .py_2()
                        .bg(rgb(0x1f2b22))
                        .border_b_2()
                        .border_color(rgb(PIXEL_OUTLINE))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(pixel_dot(ONLINE_DOT))
                                .child(caption(message, TEXT)),
                        )
                        .child(if self.busy() {
                            btn.opacity(0.5)
                        } else {
                            btn.on_click(cx.listener(|this, _, _, cx| this.apply_update(cx)))
                        }),
                )
            }
            Updates::Applying => Some(
                div()
                    .flex_none()
                    .px_5()
                    .py_2()
                    .bg(rgb(0x1f2b22))
                    .border_b_2()
                    .border_color(rgb(PIXEL_OUTLINE))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(pixel_dot(ONLINE_DOT))
                    .child(caption(
                        self.t(
                            "Actualizando Dreamsborne Launcher… Reiniciando.",
                            "Updating Dreamsborne Launcher… Restarting.",
                        ),
                        TEXT,
                    )),
            ),
            Updates::Failed(error) if update::enabled() => Some(self.retry_banner(
                ERROR,
                self.t(
                    "No se pudo comprobar si hay actualizaciones del launcher.",
                    "Could not check for launcher updates.",
                ),
                error.clone(),
                cx,
            )),
            _ if pack_needs_update => {
                let rev = self.pack.as_ref().map_or(0, |p| p.revision);
                let message = format!(
                    "{} (Rev. {rev})",
                    self.t(
                        "Hay una actualización nueva del modpack disponible",
                        "A new modpack update is available",
                    ),
                );
                let btn = pixel_button(
                    "top-sync-pack",
                    self.t("Actualizar mods", "Update mods"),
                    ButtonTone::Green,
                    Some("icons/sync.png"),
                );
                Some(
                    div()
                        .flex_none()
                        .px_5()
                        .py_2()
                        .bg(rgb(0x1f2b22))
                        .border_b_2()
                        .border_color(rgb(PIXEL_OUTLINE))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(pixel_dot(ONLINE_DOT))
                                .child(caption(message, TEXT)),
                        )
                        .child(if self.busy() {
                            btn.opacity(0.5)
                        } else {
                            btn.on_click(cx.listener(|this, _, _, cx| this.sync_only(false, cx)))
                        }),
                )
            }
            updates => {
                let detail = match updates {
                    Updates::Unreachable(error) => Some(error),
                    _ => self.pack_unreachable.as_ref(),
                }?;
                let message = if self.pack.is_some() {
                    self.t(
                        "El servidor de actualizaciones no responde. Puedes jugar con lo que ya tienes instalado.",
                        "The update server is not responding. You can play with what is already installed.",
                    )
                } else {
                    self.t(
                        "El servidor de actualizaciones no responde y todavía no hay nada instalado.",
                        "The update server is not responding and nothing is installed yet.",
                    )
                };
                Some(self.retry_banner(WARN, message, detail.clone(), cx))
            }
        }
    }

    fn retry_banner(
        &self,
        dot: u32,
        message: &'static str,
        detail: String,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex_none()
            .px_5()
            .py_2()
            .bg(rgb(if dot == ERROR { 0x2d1f1f } else { 0x2b2619 }))
            .border_b_2()
            .border_color(rgb(PIXEL_OUTLINE))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(pixel_dot(dot))
                    .child(caption(message, TEXT)),
            )
            .child(
                pixel_button(
                    "top-retry-update",
                    self.t("Reintentar", "Retry"),
                    ButtonTone::Stone,
                    None,
                )
                .tooltip(move |_, cx| cx.new(|_| Tooltip(detail.clone())).into())
                .on_click(cx.listener(|this, _, _, cx| {
                    if update::enabled() {
                        this.check_updates(cx);
                    }
                    this.refresh_pack(cx);
                })),
            )
    }

    fn play_page(&self, cx: &mut Context<Self>) -> Div {
        let mut page = div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(linear_gradient(
                180.,
                linear_color_stop(rgb(0x1e1e1e), 0.0),
                linear_color_stop(rgb(BG_DEEP), 1.0),
            ));
        if let Some(path) = self.custom_banner.as_ref().or(self.background.as_ref()) {
            page = page.child(
                img(path.clone())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            );
        }
        page.child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .justify_center()
                .pt_5()
                .child(
                    img("logo.png")
                        .w(px(400.))
                        .h(px(156.))
                        .object_fit(ObjectFit::Contain)
                        .flex_none(),
                ),
        )
        .children(self.news_line(cx))
        .child(self.shader_bar(cx))
        .child(self.dock(PANEL_ALPHA, cx))
    }

    /// Compact shader selector right above the Play dock (or Lite notice when Lite is selected).
    fn shader_bar(&self, cx: &mut Context<Self>) -> Div {
        let syncing = self.syncing();
        let game_active = self.game_active();
        if self.settings.edition == PackEdition::Lite {
            let switch_btn = pixel_button(
                "lite-to-full",
                self.t("Cambiar a Full", "Switch to Full"),
                ButtonTone::Stone,
                None,
            );
            let sub_text = if game_active {
                self.t(
                    "Cierra Minecraft para aplicar el modo Lite al volver a iniciar",
                    "Close Minecraft to apply Lite mode on next launch",
                )
            } else {
                self.t(
                    "Sin Dreams Shader ni shaderpacks · Descarga liviana y máximo rendimiento",
                    "No Dreams Shader or shaderpacks · Lighter download and maximum FPS",
                )
            };
            let sub_color = if game_active { WARN } else { 0xd0d0d0 };
            return div()
                .flex_none()
                .mx_5()
                .mb_3()
                .px_3()
                .py_2()
                .bg(rgba((BG_DEEP << 8) | PANEL_ALPHA))
                .border_1()
                .border_color(rgb(PIXEL_OUTLINE))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_xs()
                                .line_height(px(16.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(ONLINE_DOT))
                                .child("Dreamsborne SMP Lite"),
                        )
                        .child(caption(sub_text, sub_color).truncate()),
                )
                .child(if syncing {
                    switch_btn.opacity(0.5)
                } else {
                    switch_btn.on_click(
                        cx.listener(|this, _, _, cx| this.select_edition(PackEdition::Full, cx)),
                    )
                });
        }
        let busy = self.busy();
        let status_text: SharedString = if game_active {
            self.t(
                "Cierra Minecraft para cambiar el preset desde el launcher",
                "Close Minecraft to change the shader preset from the launcher",
            )
            .into()
        } else {
            match &self.shader_state {
                ShaderState::Preset(preset) => self.shader_preset_summary(*preset).into(),
                ShaderState::Custom(name) => match self.lang() {
                    Language::Es => format!("Personalizado · {name}"),
                    Language::En => format!("Custom · {name}"),
                }
                .into(),
            }
        };
        let status_color = if game_active { WARN } else { 0xd0d0d0 };

        let buttons = ShaderPreset::ALL.into_iter().fold(
            div().flex_none().flex().items_center().gap_2(),
            |row, preset| {
                let selected = self.shader_state == ShaderState::Preset(preset);
                let tone = if selected {
                    ButtonTone::Green
                } else {
                    ButtonTone::Stone
                };
                let tip = if game_active {
                    self.t(
                        "Cierra Minecraft primero para cambiar shaders desde el launcher",
                        "Close Minecraft first to change shaders from the launcher",
                    )
                    .to_owned()
                } else {
                    match self.lang() {
                        Language::Es => format!(
                            "{} · Puedes cambiarlo también en la pantalla de inicio del juego",
                            self.shader_preset_summary(preset)
                        ),
                        Language::En => format!(
                            "{} · You can also change it on the in-game title screen",
                            self.shader_preset_summary(preset)
                        ),
                    }
                };
                let btn = pixel_button(preset.id(), self.shader_preset_label(preset), tone, None)
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into());
                row.child(if busy {
                    btn.opacity(0.5)
                } else {
                    btn.on_click(
                        cx.listener(move |this, _, _, cx| this.select_shader_preset(preset, cx)),
                    )
                })
            },
        );

        div()
            .flex_none()
            .mx_5()
            .mb_3()
            .px_3()
            .py_2()
            .bg(rgba((BG_DEEP << 8) | PANEL_ALPHA))
            .border_1()
            .border_color(rgb(PIXEL_OUTLINE))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_xs()
                            .line_height(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT))
                            .child("Shaders"),
                    )
                    .child(caption(status_text, status_color).truncate()),
            )
            .child(buttons)
    }

    /// The latest patch note in one line over the artwork.
    fn news_line(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let pack = self.pack.as_ref()?;
        let changelog = pack.changelog.clone()?;
        Some(
            div()
                .id("play-news")
                .cursor_pointer()
                .flex_none()
                .mx_5()
                .mb_2()
                .h(px(38.))
                .px_3()
                .bg(rgba((BG_DEEP << 8) | PANEL_ALPHA))
                .border_1()
                .border_color(rgb(PIXEL_OUTLINE))
                .hover(|s| s.bg(rgb(BG_HOVER)).border_color(rgb(HAIRLINE_HOVER)))
                .on_click(cx.listener(|this, _, _, cx| this.go(Page::News, cx)))
                .flex()
                .items_center()
                .gap_3()
                .child(pixel_icon("icons/news.png", 16.))
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT))
                        .child(self.t("Novedades", "What's new")),
                )
                .child(caption(changelog, 0xd0d0d0).flex_1().min_w_0().truncate()),
        )
    }

    /// Bottom bar of every page: what is happening on the left, the main button on the right.
    fn dock(&self, alpha: u32, cx: &mut Context<Self>) -> Div {
        let active = self.active_launcher();
        let needs_update = self
            .pack
            .as_ref()
            .is_some_and(|pack| pack.needs_update(&self.root));

        let launcher_update_version = match &self.updates {
            Updates::Ready(update) => Some(update.version().to_string()),
            _ => None,
        };
        let launcher_check_pending = matches!(self.updates, Updates::Checking | Updates::Applying);
        let launcher_check_failed = update::enabled() && matches!(self.updates, Updates::Failed(_));

        let (status_line, status_color, fraction) = match &self.session {
            Session::Working(line, fraction) => (line.clone(), TEXT, *fraction),
            Session::Launching(_) => (
                self.t("Iniciando Minecraft…", "Launching Minecraft…")
                    .to_owned(),
                ONLINE_DOT,
                None,
            ),
            Session::Running => (
                self.t("Minecraft en ejecución", "Minecraft is running")
                    .to_owned(),
                ONLINE_DOT,
                None,
            ),
            Session::Failed(line) => (line.clone(), ERROR, None),
            Session::Notice(line) => (line.clone(), ONLINE_DOT, None),
            Session::Idle if launcher_update_version.is_some() => (
                format!(
                    "{} v{}",
                    self.t(
                        "Actualización obligatoria del launcher disponible:",
                        "Mandatory launcher update required:",
                    ),
                    launcher_update_version.as_deref().unwrap_or_default(),
                ),
                WARN,
                None,
            ),
            Session::Idle if launcher_check_pending => (
                self.t(
                    "Verificando versión del launcher…",
                    "Checking launcher version…",
                )
                .to_owned(),
                MUTED,
                None,
            ),
            Session::Idle if launcher_check_failed => (
                self.t(
                    "No se pudo verificar si el launcher está actualizado. Reintenta antes de jugar.",
                    "Could not verify launcher version. Retry before playing.",
                )
                .to_owned(),
                ERROR,
                None,
            ),
            Session::Idle if active.is_none() => (
                self.t(
                    "Instala Prism (Recomendado), Minecraft Launcher o CurseForge",
                    "Install Prism (Recommended), Minecraft Launcher, or CurseForge",
                )
                .to_owned(),
                WARN,
                None,
            ),
            Session::Idle => {
                let kind = active.expect("checked above");
                (
                    format!("{} · {}", kind.name(), game::effective_server(self.pack.as_ref())),
                    MUTED,
                    None,
                )
            }
        };

        let (cta_label, cta_enabled) = match self.session {
            Session::Working(..) => (self.t("ACTUALIZANDO…", "UPDATING…").to_owned(), false),
            Session::Launching(_) => (self.t("INICIANDO…", "LAUNCHING…").to_owned(), false),
            Session::Running => (self.t("EN EJECUCIÓN", "RUNNING").to_owned(), false),
            _ if launcher_check_pending => (self.t("VERIFICANDO…", "CHECKING…").to_owned(), false),
            _ if launcher_update_version.is_some() => (
                format!(
                    "{} v{}",
                    self.t("ACTUALIZAR LAUNCHER", "UPDATE LAUNCHER"),
                    launcher_update_version.as_deref().unwrap_or_default(),
                ),
                true,
            ),
            _ if launcher_check_failed => (
                self.t("REINTENTAR UPDATE", "RETRY UPDATE").to_owned(),
                true,
            ),
            _ if active.is_none() => (self.t("INSTALAR PRISM", "INSTALL PRISM").to_owned(), true),
            _ if active.is_some_and(|k| !k.supports_direct_launch()) && needs_update => {
                (self.t("ACTUALIZAR Y ABRIR", "UPDATE & OPEN").to_owned(), true)
            }
            _ if active.is_some_and(|k| !k.supports_direct_launch()) => {
                (self.t("SINCRONIZAR Y ABRIR", "SYNC & OPEN").to_owned(), true)
            }
            _ if needs_update => (self.t("ACTUALIZAR Y JUGAR", "UPDATE & PLAY").to_owned(), true),
            _ => (self.t("JUGAR", "PLAY").to_owned(), true),
        };

        let cta = pixel_play_button("play-cta", cta_label, cta_enabled).when(cta_enabled, |btn| {
            btn.on_click(cx.listener(|this, _, _, cx| this.play(cx)))
        });

        let bridge_icon = active.map_or("icons/smp.png", LauncherKind::icon_asset);
        // An error takes the whole space, and the tooltip has what still does not fit.
        let failed = matches!(self.session, Session::Failed(_));
        let error = failed.then(|| status_line.clone());
        let state = div()
            .id("dock-state")
            .cursor_pointer()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_5()
            .hover(|s| s.bg(rgba(0xffffff0d)))
            .when_some(error, |el, error| {
                el.tooltip(move |_, cx| cx.new(|_| Tooltip(error.clone())).into())
            })
            .on_click(cx.listener(|this, _, _, cx| this.go(Page::Settings, cx)))
            .flex()
            .items_center()
            .gap_3()
            .child(pixel_icon(bridge_icon, 28.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .when(!failed, |col| {
                        col.child(
                            div()
                                .text_sm()
                                .line_height(px(18.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(TEXT))
                                .truncate()
                                .child(self.settings.prism_instance.clone()),
                        )
                    })
                    .child(
                        caption(status_line, status_color)
                            .line_clamp(if failed { 3 } else { 2 })
                            .text_ellipsis(),
                    )
                    .when_some(fraction, |col, fraction| {
                        col.child(
                            div()
                                .mt_1()
                                .h(px(8.))
                                .w_full()
                                .border_1()
                                .border_color(rgb(PIXEL_OUTLINE))
                                .bg(rgb(BG_DEEP))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(fraction.clamp(0., 1.)))
                                        .bg(rgb(GREEN_FACE))
                                        .child(div().h(px(2.)).w_full().bg(rgb(GREEN_TOP))),
                                ),
                        )
                    }),
            );

        div()
            .flex_none()
            .h(px(80.))
            .bg(rgba((BG_BAR << 8) | alpha))
            .border_t_2()
            .border_color(rgb(PIXEL_OUTLINE))
            .flex()
            .items_center()
            .child(state)
            .child(div().flex_none().pr_5().child(cta))
    }

    fn mods_page(&self, cx: &mut Context<Self>) -> Div {
        let folder = game::instance_folder(&self.root, &self.settings, &self.detected)
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| {
                self.t(
                    "La instancia se crea al actualizar por primera vez.",
                    "The instance is created by the first update.",
                )
                .to_owned()
            });
        let tools = div()
            .flex_none()
            .flex()
            .gap_2()
            .child(
                pixel_button(
                    "mods-repair",
                    self.t("Verificar y reparar", "Verify & Repair"),
                    ButtonTone::Stone,
                    Some("icons/sync.png"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.sync_only(true, cx))),
            )
            .child(
                pixel_button(
                    "mods-folder",
                    self.t("Carpeta", "Folder"),
                    ButtonTone::Stone,
                    Some("icons/folder.png"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.show_instance_folder(cx))),
            )
            .child(
                pixel_button(
                    "mods-log",
                    self.t("Último log", "Latest Log"),
                    ButtonTone::Stone,
                    Some("icons/news.png"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_latest_log(cx))),
            );
        let body = page_body("mods-page").child(page_heading("Mods", folder).child(tools));

        let body = match &self.pack {
            Some(pack) => body
                .child(self.pack_facts(pack))
                .children(self.optional_mods(pack, cx))
                .child(self.installed_mods(pack)),
            None => body.child(
                pixel_panel().child(pixel_box_body().child(label(
                    self.t(
                        "Pulsa el botón verde para descargar Minecraft, Fabric y los mods de Dreamsborne.",
                        "Press the green button to download Minecraft, Fabric and the Dreamsborne mods.",
                    ),
                    MUTED,
                ))),
            ),
        };
        self.page_with_dock(body, cx)
    }

    fn page_with_dock(&self, body: Stateful<Div>, cx: &mut Context<Self>) -> Div {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(body)
            .child(self.dock(0xff, cx))
    }

    fn pack_facts(&self, pack: &Pack) -> Div {
        let (resource_pack, detail) = match &pack.resource_pack {
            Some(rp) => (
                megabytes(rp.size),
                format!("{} · SHA-1 {}", rp.target, rp.sha1),
            ),
            None => (
                self.t("Ninguno", "None").to_owned(),
                self.t(
                    "Este pack no trae resource pack.",
                    "This pack has no resource pack.",
                )
                .to_owned(),
            ),
        };
        let fact = |name: &'static str, value: String| {
            div()
                .flex_1()
                .min_w_0()
                .px_4()
                .py_3()
                .flex()
                .flex_col()
                .child(caption(name, MUTED))
                .child(
                    div()
                        .text_size(px(16.))
                        .line_height(px(22.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT))
                        .truncate()
                        .child(value),
                )
        };
        pixel_panel().flex_none().child(
            div()
                .flex()
                .child(fact("Minecraft", pack.minecraft.clone()))
                .child(fact("Fabric", pack.fabric.clone()))
                .child(fact(
                    self.t("Versión del pack", "Pack version"),
                    format!("Rev. {}", pack.revision),
                ))
                .child(
                    fact("Resource pack", resource_pack)
                        .id("fact-resource-pack")
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(detail.clone())).into()),
                ),
        )
    }

    fn optional_mods(&self, pack: &Pack, cx: &mut Context<Self>) -> Option<Div> {
        let optionals = pack.optional_mods();
        if optionals.is_empty() {
            return None;
        }
        let panel = pixel_panel().flex_none().child(panel_heading(
            self.t("Opcionales", "Optional"),
            self.t(
                "Se instalan al volver a entrar",
                "Installed the next time you play",
            ),
        ));
        Some(
            optionals
                .into_iter()
                .enumerate()
                .fold(panel, |panel, (index, (entry, meta))| {
                    let enabled = self.settings.is_optional_enabled(&meta.id, meta.default);
                    let id = meta.id.clone();
                    let switch =
                        pixel_switch(SharedString::from(format!("opt-{}", meta.id)), enabled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings.set_optional_enabled(&id, !enabled);
                                this.save_settings();
                                cx.notify();
                            }));
                    panel
                        .when(index > 0, |panel| panel.child(divider()))
                        .child(setting_row(
                            meta.label.clone(),
                            megabytes(entry.size),
                            switch,
                        ))
                }),
        )
    }

    fn installed_mods(&self, pack: &Pack) -> Div {
        let active = pack.active_mods(&self.settings);
        let total = active.iter().map(|entry| entry.size).sum();
        let column = |entries: &[&ModEntry]| {
            entries.iter().fold(
                div().flex_1().min_w_0().flex().flex_col().gap_1(),
                |col, entry| {
                    col.child(
                        div()
                            .flex()
                            .justify_between()
                            .gap_3()
                            .child(
                                caption(
                                    entry
                                        .name
                                        .strip_suffix(".jar")
                                        .unwrap_or(&entry.name)
                                        .to_owned(),
                                    TEXT,
                                )
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                            )
                            .child(caption(megabytes(entry.size), SUBTLE).flex_none()),
                    )
                },
            )
        };
        let (left, right) = active.split_at(active.len().div_ceil(2));
        pixel_panel()
            .flex_none()
            .child(panel_heading(
                self.t("Instalados", "Installed"),
                format!("{} mods · {}", active.len(), megabytes(total)),
            ))
            .child(
                div()
                    .px_4()
                    .py_3()
                    .flex()
                    .gap_8()
                    .child(column(left))
                    .child(column(right)),
            )
    }

    fn news_page(&self, cx: &mut Context<Self>) -> Div {
        let heading = self
            .pack
            .as_ref()
            .map(|p| format!("{} · Rev. {}", crate::channel::INSTANCE_DISPLAY_NAME, p.revision))
            .unwrap_or_else(|| crate::channel::INSTANCE_DISPLAY_NAME.to_owned());
        let changelog = self
            .pack
            .as_ref()
            .and_then(|p| p.changelog.clone())
            .unwrap_or_else(|| {
                self.t(
                    "Aquí aparecerán los cambios de cada actualización.",
                    "The changes of each update will appear here.",
                )
                .to_owned()
            });
        let artwork = self.background.as_ref().map(|path| {
            div()
                .relative()
                .h(px(190.))
                .w_full()
                .overflow_hidden()
                .border_b_1()
                .border_color(rgb(PIXEL_OUTLINE))
                .child(
                    img(path.clone())
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
        });

        let body = page_body("news-page")
            .child(page_heading(
                self.t("Novedades", "What's new"),
                self.t(
                    "Lo que cambió en la última actualización",
                    "What changed in the latest update",
                ),
            ))
            .child(
                pixel_panel().flex_none().children(artwork).child(
                    pixel_box_body()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(TEXT))
                                .child(heading),
                        )
                        .child(label(changelog, 0xc8c8c8)),
                ),
            );
        self.page_with_dock(body, cx)
    }

    fn bridge_card(&self, kind: LauncherKind, cx: &mut Context<Self>) -> Stateful<Div> {
        let installed = self.detected.is_installed(kind);
        let selected = self.active_launcher() == Some(kind);
        let hint = match (kind, installed) {
            (_, false) => self.t("No instalado", "Not installed"),
            (LauncherKind::Prism, true) => {
                self.t("Un clic y entras directo", "One click and you are in")
            }
            (LauncherKind::Official, true) => self.t(
                "Se abre y pulsas Jugar en su perfil",
                "Opens; press Play on its profile",
            ),
            (LauncherKind::CurseForge, true) => self.t("Experimental", "Experimental"),
        };
        let action = if selected {
            pixel_badge(self.t("EN USO", "IN USE"), GREEN_FACE)
        } else if installed {
            pixel_badge(self.t("USAR", "USE"), STONE_FACE)
        } else {
            pixel_badge(self.t("INSTALAR", "INSTALL"), STONE_FACE)
        };
        let path = self
            .detected
            .display_path(kind)
            .unwrap_or_else(|| kind.download_url().to_owned());

        div()
            .id(SharedString::from(format!("bridge-{kind:?}")))
            .cursor_pointer()
            .flex_1()
            .min_w_0()
            .p_3()
            .bg(rgb(if selected { BG_ACTIVE_ROW } else { BG_MAIN }))
            .border_1()
            .border_color(rgb(if selected { ONLINE_DOT } else { PIXEL_OUTLINE }))
            .hover(move |s| {
                s.bg(rgb(BG_HOVER)).border_color(rgb(if selected {
                    GREEN_BORDER_HOVER
                } else {
                    HAIRLINE_HOVER
                }))
            })
            .tooltip(move |_, cx| cx.new(|_| Tooltip(path.clone())).into())
            .on_click(cx.listener(move |this, _, _, cx| this.select_launcher(kind, cx)))
            .flex()
            .flex_col()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(pixel_icon(kind.icon_asset(), 24.).when(!installed, |i| i.opacity(0.45)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(if installed { TEXT } else { MUTED }))
                                    .truncate()
                                    .child(kind.name()),
                            )
                            .child(caption(hint, if installed { MUTED } else { SUBTLE })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(action)
                    .when(kind.is_recommended(), |row| {
                        row.child(caption(self.t("Recomendado", "Recommended"), ONLINE_DOT))
                    }),
            )
    }

    fn bridge_panel(&self, cx: &mut Context<Self>) -> Div {
        let cards = LauncherKind::ALL
            .into_iter()
            .fold(div().flex().gap_3(), |row, kind| {
                row.child(self.bridge_card(kind, cx))
            });
        let tools = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                pixel_button(
                    "settings-locate-prism",
                    self.t("Buscar Prism…", "Locate Prism…"),
                    ButtonTone::Stone,
                    Some("icons/folder.png"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.browse_prism_executable(cx))),
            )
            .child(
                pixel_button(
                    "settings-locate-prism-data",
                    self.t("Carpeta de datos de Prism…", "Prism data folder…"),
                    ButtonTone::Stone,
                    Some("icons/folder.png"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.browse_prism_data_dir(cx))),
            )
            .child(
                pixel_button(
                    "settings-redetect",
                    self.t("Volver a detectar", "Detect again"),
                    ButtonTone::Stone,
                    Some("icons/sync.png"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.redetect_launchers(cx))),
            );
        pixel_panel()
            .flex_none()
            .child(panel_heading(
                self.t("Con qué se abre Minecraft", "What opens Minecraft"),
                self.t("Necesitas al menos uno", "You need at least one"),
            ))
            .child(pixel_box_body().gap_3().child(cards).child(tools))
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> Div {
        let tone = |selected: bool| {
            if selected {
                ButtonTone::Green
            } else {
                ButtonTone::Stone
            }
        };
        let ram = RAM_PRESETS_GB
            .iter()
            .fold(div().flex_none().flex().gap_1(), |row, &gb| {
                row.child(
                    pixel_button(
                        SharedString::from(format!("ram-{gb}")),
                        format!("{gb} GB"),
                        tone(self.settings.memory_gb == gb),
                        None,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings.memory_gb = gb;
                        this.save_settings();
                        cx.notify();
                    })),
                )
            });
        let language = [
            (Language::Es, "lang-es", "Español"),
            (Language::En, "lang-en", "English"),
        ]
        .into_iter()
        .fold(div().flex_none().flex().gap_1(), |row, (lang, id, name)| {
            row.child(
                pixel_button(id, name, tone(self.lang() == lang), None).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.settings.language = lang;
                        this.save_settings();
                        cx.notify();
                    },
                )),
            )
        });
        let auto_connect = pixel_switch("toggle-autoconnect", self.settings.auto_connect).on_click(
            cx.listener(|this, _, _, cx| {
                this.settings.auto_connect = !this.settings.auto_connect;
                this.save_settings();
                cx.notify();
            }),
        );
        let game = pixel_panel()
            .flex_none()
            .child(panel_heading(self.t("Juego", "Game"), ""))
            .child(setting_row(
                self.t("Memoria RAM", "Memory (RAM)"),
                self.t("6 GB va bien en la mayoría de PC", "6 GB suits most PCs"),
                ram,
            ))
            .child(divider())
            .child(setting_row(
                self.t("Entrar directo al servidor", "Join the server directly"),
                self.t(
                    "Al abrir con Prism, saltas el menú de Minecraft",
                    "With Prism, skips the Minecraft menu",
                ),
                auto_connect,
            ))
            .child(divider())
            .child(setting_row(
                self.t("Idioma", "Language"),
                self.t("Solo de este launcher", "Of this launcher only"),
                language,
            ));

        let (uninstall_hint, uninstall) = if self.confirm_uninstall {
            (
                self.t(
                    "¿Confirmar? Se borran las instancias de Dreamsborne en Prism, Oficial y CurseForge, y este launcher.",
                    "Confirm? This removes the Dreamsborne instances from Prism, Official and CurseForge, and this launcher.",
                ),
                div()
                    .flex_none()
                    .flex()
                    .gap_2()
                    .child(
                        pixel_button(
                            "uninstall-confirm",
                            self.t("Sí, desinstalar", "Yes, uninstall"),
                            ButtonTone::Danger,
                            Some("icons/trash.png"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.uninstall_launcher(cx))),
                    )
                    .child(
                        pixel_button(
                            "uninstall-cancel",
                            self.t("Cancelar", "Cancel"),
                            ButtonTone::Stone,
                            None,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_uninstall = false;
                            cx.notify();
                        })),
                    ),
            )
        } else {
            (
                self.t(
                    "Borra el launcher, su caché y las instancias de Dreamsborne. No toca tus otros perfiles ni cuentas.",
                    "Removes the launcher, its cache and the Dreamsborne instances. Leaves other profiles and accounts untouched.",
                ),
                div().flex_none().child(
                    pixel_button(
                        "uninstall-request",
                        self.t("Desinstalar…", "Uninstall…"),
                        ButtonTone::Stone,
                        Some("icons/trash.png"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm_uninstall = true;
                        cx.notify();
                    })),
                ),
            )
        };

        let body = page_body("settings-page")
            .child(page_heading(
                self.t("Ajustes", "Settings"),
                self.t("Se guardan solos", "Saved automatically"),
            ))
            .child(self.bridge_panel(cx))
            .child(game)
            .child(pixel_panel().flex_none().child(setting_row(
                self.t("Desinstalar Dreamsborne", "Uninstall Dreamsborne"),
                uninstall_hint,
                uninstall,
            )));
        self.page_with_dock(body, cx)
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", (bytes as f64 / 1_000_000.0).max(0.1))
}

struct Tooltip(String);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        pixel_panel()
            .max_w(px(400.))
            .child(pixel_box_body().child(label(self.0.clone(), TEXT)))
    }
}

impl Render for Launcher {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.page {
            Page::Play => self.play_page(cx),
            Page::Mods => self.mods_page(cx),
            Page::News => self.news_page(cx),
            Page::Settings => self.settings_page(cx),
        };

        div()
            .id("launcher")
            .size_full()
            .flex()
            .bg(rgb(BG_MAIN))
            .text_color(rgb(TEXT))
            .font_family(UI_FONT)
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .when_some(self.top_update_banner(cx), |col, banner| col.child(banner))
                    .child(content)
                    .child(
                        div()
                            .flex_none()
                            .py_1()
                            .px_4()
                            .bg(rgb(BG_DEEP))
                            .border_t_2()
                            .border_color(rgb(PIXEL_OUTLINE))
                            .flex()
                            .justify_center()
                            .child(caption(
                                "NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.",
                                SUBTLE,
                            )),
                    ),
            )
    }
}

pub fn launch_app(
    root: PathBuf,
    pack: Option<Pack>,
    settings: Settings,
    instance_lock: Arc<Mutex<Option<File>>>,
) {
    gpui_platform::application()
        .with_assets(Icons)
        .run(move |cx: &mut App| {
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let bounds = gpui::Bounds::centered(None, gpui::size(px(1100.), px(640.)), cx);
            let result = cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                    window_min_size: Some(gpui::size(px(880.), px(560.))),
                    titlebar: Some(gpui::TitlebarOptions {
                        title: Some(crate::channel::APP_TITLE.into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |_, cx| cx.new(|cx| Launcher::new(root, pack, settings, instance_lock, cx)),
            );
            if let Err(error) = result {
                eprintln!("No se pudo abrir Dreamsborne Launcher: {error:#}");
                cx.quit();
            } else {
                cx.activate(true);
            }
        });
}
