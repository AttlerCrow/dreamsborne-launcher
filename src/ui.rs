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
    game::{self, LaunchOutcome, Progress},
    pack::Pack,
    prism::PRISM_DOWNLOAD_URL,
    settings::{Language, LauncherKind, RAM_PRESETS_GB, Settings},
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
    Installation,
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
    confirm_uninstall: bool,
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
            confirm_uninstall: false,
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

    fn save_settings(&mut self) {
        if let Err(error) = self.settings.save(&self.root) {
            self.session = Session::Failed(format!(
                "{}: {error}",
                self.t("No se pudieron guardar los ajustes", "Could not save settings")
            ));
        }
    }

    fn redetect_launchers(&mut self, cx: &mut Context<Self>) {
        self.detected = DetectedLaunchers::detect(&self.settings);
        self.custom_banner = find_custom_banner(&self.root);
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
                force_repair,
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
            .min_w(px(224.))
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
                    .h(px(38.))
                    .px_6()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(shadow_text(text, 16., 0xffffff, GREEN_TEXT_SHADOW, 1.)),
            )
            .child(div().h(px(3.)).w_full().bg(rgb(GREEN_BOTTOM)))
    } else {
        div()
            .id(id)
            .min_w(px(224.))
            .border_1()
            .border_color(rgb(PIXEL_OUTLINE))
            .bg(rgb(0x2a2a2a))
            .flex()
            .flex_col()
            .child(div().h(px(1.)).w_full().bg(rgb(HAIRLINE_TOP)))
            .child(
                div()
                    .h(px(40.))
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

fn nav_tab(id: &'static str, text: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .h(px(34.))
        .px_2()
        .flex()
        .flex_col()
        .justify_between()
        .items_center()
        .hover(|s| s.bg(rgb(BG_HOVER)))
        .child(div().h(px(3.)))
        .child(
            div()
                .text_sm()
                .font_weight(if active {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(rgb(if active { TEXT } else { MUTED }))
                .child(text),
        )
        .child(
            div()
                .h(px(3.))
                .w_full()
                .bg(if active {
                    rgb(ONLINE_DOT)
                } else {
                    rgba(0x00000000)
                }),
        )
}

fn sidebar_row(
    id: &'static str,
    icon_asset: &'static str,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    active: bool,
    dimmed: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .when(!dimmed, |el| el.cursor_pointer())
        .w_full()
        .bg(if active {
            rgb(BG_ACTIVE_ROW)
        } else {
            rgb(BG_BAR)
        })
        .border_b_1()
        .border_color(rgb(PIXEL_OUTLINE))
        .when(!dimmed && !active, |el| el.hover(|s| s.bg(rgb(BG_HOVER))))
        .flex()
        .flex_col()
        .child(div().h(px(1.)).w_full().bg(rgb(if active {
            HAIRLINE_HOVER
        } else {
            HAIRLINE_TOP
        })))
        .child(
            div()
                .h(px(50.))
                .pr_3()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(3.))
                        .h_full()
                        .bg(if active {
                            rgb(ONLINE_DOT)
                        } else {
                            rgba(0x00000000)
                        }),
                )
                .child(
                    div()
                        .when(dimmed, |el| el.opacity(0.45))
                        .child(pixel_icon(icon_asset, 26.)),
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
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(if dimmed {
                                    SUBTLE
                                } else if active {
                                    TEXT
                                } else {
                                    0xdadada
                                }))
                                .child(title.into()),
                        )
                        .when_some(subtitle, |col, sub| col.child(caption(sub, SUBTLE))),
                ),
        )
}

fn sidebar_footer_row(
    id: &'static str,
    icon_asset: &'static str,
    text: &'static str,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .w_full()
        .bg(if active {
            rgb(BG_ACTIVE_ROW)
        } else {
            rgb(BG_BAR)
        })
        .border_t_1()
        .border_color(rgb(PIXEL_OUTLINE))
        .when(!active, |el| el.hover(|s| s.bg(rgb(BG_HOVER))))
        .flex()
        .flex_col()
        .child(div().h(px(1.)).w_full().bg(rgb(if active {
            HAIRLINE_HOVER
        } else {
            HAIRLINE_TOP
        })))
        .child(
            div()
                .h(px(40.))
                .pr_3()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(3.))
                        .h_full()
                        .bg(if active {
                            rgb(ONLINE_DOT)
                        } else {
                            rgba(0x00000000)
                        }),
                )
                .child(pixel_icon(icon_asset, 18.))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(if active { TEXT } else { 0xd8d8d8 }))
                        .child(text),
                ),
        )
}

impl Launcher {
    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let active = self.active_launcher();
        let (bridge_icon, bridge_title, bridge_dot, bridge_sub) = match active {
            Some(kind) => {
                let exists = self.detected.instance_exists(
                    kind,
                    &self.root,
                    &self.settings.prism_instance,
                );
                let sub = if exists {
                    self.t("Puente listo · Abrir", "Bridge ready · Open")
                } else {
                    self.t("Detectado · Abrir", "Detected · Open")
                };
                (kind.icon_asset(), kind.name(), ONLINE_DOT, sub)
            }
            None => (
                "icons/prism.png",
                "Prism Launcher",
                WARN,
                self.t("Instalar puente", "Install bridge"),
            ),
        };

        let top_bridge = div()
            .id("sidebar-bridge")
            .cursor_pointer()
            .w_full()
            .h(px(64.))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .border_b_2()
            .border_color(rgb(PIXEL_OUTLINE))
            .hover(|s| s.bg(rgb(BG_HOVER)))
            .on_click(cx.listener(|this, _, _, cx| this.open_active_launcher(cx)))
            .child(
                div()
                    .relative()
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(pixel_icon(bridge_icon, 26.))
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .right_0()
                            .child(pixel_dot(bridge_dot)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT))
                            .child(bridge_title),
                    )
                    .child(caption(bridge_sub, MUTED)),
            );

        div()
            .w(px(222.))
            .flex_none()
            .h_full()
            .bg(rgb(BG_BAR))
            .border_r_2()
            .border_color(rgb(PIXEL_OUTLINE))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(top_bridge)
                    .child(
                        sidebar_row(
                            "inst-smp",
                            "icons/smp.png",
                            crate::channel::INSTANCE_DISPLAY_NAME,
                            Some(
                                self.pack
                                    .as_ref()
                                    .map(|p| format!("{} · Fabric {}", p.minecraft, p.fabric))
                                    .unwrap_or_else(|| "26.4 · Fabric".to_owned())
                                    .into(),
                            ),
                            true,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page = Page::Play;
                            cx.notify();
                        })),
                    )
                    .child(sidebar_row(
                        "inst-rpg",
                        "icons/rpg.png",
                        "Dreamsborne RPG",
                        Some(self.t("Próximamente", "Coming soon").into()),
                        false,
                        true,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        sidebar_footer_row(
                            "side-news",
                            "icons/news.png",
                            self.t("NOVEDADES", "PATCH NOTES"),
                            self.page == Page::News,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page = Page::News;
                            cx.notify();
                        })),
                    )
                    .child(
                        sidebar_footer_row(
                            "side-settings",
                            "icons/settings.png",
                            self.t("AJUSTES", "SETTINGS"),
                            self.page == Page::Settings,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page = Page::Settings;
                            this.confirm_uninstall = false;
                            cx.notify();
                        })),
                    )
                    .child(
                        sidebar_footer_row(
                            "side-folder",
                            "icons/folder.png",
                            self.t("CARPETA", "FOLDER"),
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.show_instance_folder(cx))),
                    )
                    .child(
                        div()
                            .h(px(30.))
                            .px_4()
                            .border_t_2()
                            .border_color(rgb(0x161616))
                            .bg(rgb(0x1b1b1b))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(caption(
                                crate::channel::VERSION_LABEL,
                                if crate::channel::IS_DEV { 0xf5a623 } else { SUBTLE },
                            ))
                            .child(caption(format!("{} GB", self.settings.memory_gb), SUBTLE)),
                    ),
            )
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let (ping_text, ping_color) = match &self.ping {
            PingState::Checking => (self.t("Comprobando…", "Checking…").to_owned(), SUBTLE),
            PingState::Online(info) => (
                format!("Online · {}/{} ({} ms)", info.online, info.max, info.latency_ms),
                ONLINE_DOT,
            ),
            PingState::Offline => (self.t("Offline", "Offline").to_owned(), ERROR),
        };

        div()
            .h(px(64.))
            .flex_none()
            .px_5()
            .bg(rgb(BG_BAR))
            .border_b_2()
            .border_color(rgb(PIXEL_OUTLINE))
            .flex()
            .items_end()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(MUTED))
                                    .child("DREAMSBORNE SMP"),
                            )
                            .when(crate::channel::IS_DEV, |row| {
                                row.child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.))
                                        .bg(rgb(0x4a3108))
                                        .border_1()
                                        .border_color(rgb(0xf5a623))
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0xf5a623))
                                        .child("DEV"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                nav_tab(
                                    "tab-play",
                                    self.t("Jugar", "Play"),
                                    self.page == Page::Play,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.page = Page::Play;
                                    cx.notify();
                                })),
                            )
                            .child(
                                nav_tab(
                                    "tab-install",
                                    self.t("Instalación", "Installation"),
                                    self.page == Page::Installation,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.page = Page::Installation;
                                    cx.notify();
                                })),
                            )
                            .child(
                                nav_tab(
                                    "tab-news",
                                    self.t("Notas de la actualización", "Patch Notes"),
                                    self.page == Page::News,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.page = Page::News;
                                    cx.notify();
                                })),
                            )
                            .child(
                                nav_tab(
                                    "tab-settings",
                                    self.t("Ajustes", "Settings"),
                                    self.page == Page::Settings,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.page = Page::Settings;
                                    this.confirm_uninstall = false;
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .child(
                div()
                    .pb_2()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .id("server-ping")
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .border_1()
                            .border_color(rgb(PIXEL_OUTLINE))
                            .bg(rgb(0x1b1b1b))
                            .hover(|s| s.bg(rgb(BG_HOVER)).border_color(rgb(HAIRLINE_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_ping(cx)))
                            .child(pixel_dot(ping_color))
                            .child(caption(ping_text, TEXT)),
                    ),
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
            Updates::Failed(error) if update::enabled() => {
                let error = error.clone();
                Some(
                    div()
                        .flex_none()
                        .px_5()
                        .py_2()
                        .bg(rgb(0x2d1f1f))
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
                                .child(pixel_dot(ERROR))
                                .child(caption(
                                    self.t(
                                        "No se pudo comprobar si hay actualizaciones del launcher.",
                                        "Could not check for launcher updates.",
                                    ),
                                    TEXT,
                                )),
                        )
                        .child(
                            pixel_button(
                                "top-retry-update",
                                self.t("Reintentar", "Retry"),
                                ButtonTone::Stone,
                                None,
                            )
                            .tooltip(move |_, cx| cx.new(|_| Tooltip(error.clone())).into())
                            .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
                        ),
                )
            }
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
            _ => None,
        }
    }

    fn play_page(&self, cx: &mut Context<Self>) -> Div {
        let hero = div()
            .flex_1()
            .min_h(px(230.))
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .pt_4()
            .child(
                img("logo.png")
                    .w(px(360.))
                    .h(px(144.))
                    .object_fit(ObjectFit::Contain)
                    .flex_none(),
            );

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
        page.child(hero)
            .child(self.play_strip(cx))
            .child(self.lower_feed(cx))
    }

    fn play_strip(&self, cx: &mut Context<Self>) -> Div {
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
        let version_box = div()
            .id("strip-bridge-box")
            .cursor_pointer()
            .px_3()
            .py_2()
            .bg(rgb(0x181818))
            .border_1()
            .border_color(rgb(PIXEL_OUTLINE))
            .hover(|s| s.bg(rgb(BG_HOVER)).border_color(rgb(HAIRLINE_HOVER)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.page = Page::Settings;
                this.confirm_uninstall = false;
                cx.notify();
            }))
            .flex()
            .items_center()
            .gap_3()
            .child(pixel_icon(bridge_icon, 22.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT))
                            .child(self.settings.prism_instance.clone()),
                    )
                    .child(caption(status_line, status_color)),
            );

        div()
            .flex_none()
            .bg(rgba((BG_BAR << 8) | PANEL_ALPHA))
            .border_t_2()
            .border_b_2()
            .border_color(rgb(PIXEL_OUTLINE))
            .flex()
            .flex_col()
            .child(div().h(px(2.)).w_full().bg(rgba((0x323232 << 8) | PANEL_ALPHA)))
            .child(
                div()
                    .px_5()
                    .py_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(div().flex_1().min_w_0().child(version_box))
                    .child(cta)
                    .child(div().flex_1()),
            )
            .when_some(fraction, |strip, fraction| {
                strip.child(
                    div()
                        .px_5()
                        .pb_3()
                        .child(
                            div()
                                .h(px(12.))
                                .w_full()
                                .border_2()
                                .border_color(rgb(PIXEL_OUTLINE))
                                .bg(rgb(BG_DEEP))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(fraction.clamp(0., 1.)))
                                        .bg(rgb(GREEN_FACE))
                                        .flex()
                                        .flex_col()
                                        .justify_between()
                                        .child(div().h(px(2.)).w_full().bg(rgb(GREEN_TOP)))
                                        .child(div().h(px(2.)).w_full().bg(rgb(GREEN_BOTTOM))),
                                ),
                        ),
                )
            })
    }

    fn lower_feed(&self, cx: &mut Context<Self>) -> Div {
        let active_name = self
            .active_launcher()
            .map_or("Prism Launcher", LauncherKind::name);
        let pack_summary = match &self.pack {
            Some(p) => format!(
                "{} mods{} · Rev. {}",
                p.active_mods(&self.settings).len(),
                if p.resource_pack.is_some() {
                    " · Resource Pack integrado"
                } else {
                    ""
                },
                p.revision
            ),
            None => match self.lang() {
                Language::Es => format!("Instancia lista para sincronizar en {active_name}."),
                Language::En => format!("Instance ready to sync into {active_name}."),
            },
        };

        let changelog = self
            .pack
            .as_ref()
            .and_then(|p| p.changelog.clone())
            .unwrap_or_else(|| {
                self.t(
                    "Sin notas todavía. Aquí aparecerán los cambios de cada actualización del pack.",
                    "No patch notes yet. Pack update notes will appear here.",
                )
                .to_owned()
            });

        div()
            .flex_none()
            .px_5()
            .py_4()
            .flex()
            .gap_3()
            .child(
                div()
                    .id("feed-install")
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .border_1()
                    .border_color(rgb(PIXEL_OUTLINE))
                    .bg(rgba((BG_PANEL << 8) | PANEL_ALPHA))
                    .hover(|s| s.bg(rgb(BG_HOVER)).border_color(rgb(HAIRLINE_HOVER)))
                    .flex()
                    .flex_col()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = Page::Installation;
                        cx.notify();
                    }))
                    .child(div().h(px(1.)).w_full().bg(rgb(HAIRLINE_TOP)))
                    .child(
                        div()
                            .p_4()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(pixel_icon("icons/smp.png", 26.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(TEXT))
                                            .child(self.t("Instalación", "Installation")),
                                    )
                                    .child(caption(pack_summary, MUTED)),
                            ),
                    ),
            )
            .child(
                div()
                    .id("feed-news")
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .border_1()
                    .border_color(rgb(PIXEL_OUTLINE))
                    .bg(rgba((BG_PANEL << 8) | PANEL_ALPHA))
                    .hover(|s| s.bg(rgb(BG_HOVER)).border_color(rgb(HAIRLINE_HOVER)))
                    .flex()
                    .flex_col()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = Page::News;
                        cx.notify();
                    }))
                    .child(div().h(px(1.)).w_full().bg(rgb(HAIRLINE_TOP)))
                    .child(
                        div()
                            .p_4()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(pixel_icon("icons/news.png", 26.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(TEXT))
                                            .child(self.t(
                                                "Notas de la actualización",
                                                "Patch Notes",
                                            )),
                                    )
                                    .child(caption(changelog, MUTED)),
                            ),
                    ),
            )
    }

    fn installation_page(&self, cx: &mut Context<Self>) -> Div {
        let active_name = self
            .active_launcher()
            .map_or("Prism Launcher", LauncherKind::name);
        let folder_hint = game::instance_folder(&self.root, &self.settings, &self.detected)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| {
                format!(
                    "PrismLauncher/instances/{}",
                    crate::channel::DEFAULT_INSTANCE_ID
                )
            });

        let mut body = div()
            .flex_1()
            .min_h_0()
            .bg(rgb(BG_MAIN))
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(section_title(self.t("Instalación", "Installation")))
                            .child(caption(format!("{active_name} · {folder_hint}"), MUTED)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                pixel_button(
                                    "inst-repair",
                                    self.t("Verificar y reparar", "Verify & Repair"),
                                    ButtonTone::Green,
                                    Some("icons/sync.png"),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.sync_only(true, cx);
                                })),
                            )
                            .child(
                                pixel_button(
                                    "inst-log",
                                    self.t("Último log", "Latest Log"),
                                    ButtonTone::Stone,
                                    Some("icons/news.png"),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_latest_log(cx);
                                })),
                            ),
                    ),
            );

        if let Some(pack) = &self.pack {
            let active = pack.active_mods(&self.settings);
            let rp_text = match &pack.resource_pack {
                Some(rp) => format!(
                    "{} ({:.1} MB · SHA-1 {}…)",
                    rp.target,
                    rp.size as f64 / 1_000_000.0,
                    &rp.sha1[..8]
                ),
                None => self.t("Ninguno", "None").to_owned(),
            };
            body = body
                .child(
                    pixel_panel().child(
                        div()
                            .p_4()
                            .flex()
                            .justify_between()
                            .gap_4()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(caption("Minecraft / Fabric", MUTED))
                                    .child(label(
                                        format!(
                                            "{} · Fabric {} · Rev. {}",
                                            pack.minecraft, pack.fabric, pack.revision
                                        ),
                                        TEXT,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(caption("Resource Pack", MUTED))
                                    .child(label(rp_text, TEXT)),
                            ),
                    ),
                )
                .child(
                    pixel_panel().flex_1().min_h_0().child(
                        pixel_box_body()
                            .gap_2()
                            .child(caption(
                                format!(
                                    "{} ({})",
                                    self.t("Mods activos", "Active mods"),
                                    active.len()
                                ),
                                MUTED,
                            ))
                            .child(active.iter().take(12).fold(
                                div().flex().flex_col().gap_1(),
                                |col, m| {
                                    col.child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .child(caption(m.name.clone(), TEXT))
                                            .child(caption(
                                                format!(
                                                    "{:.1} MB",
                                                    (m.size as f64 / 1_000_000.0).max(0.1)
                                                ),
                                                SUBTLE,
                                            )),
                                    )
                                },
                            ))
                            .when(active.len() > 12, |c| {
                                c.child(caption(
                                    format!(
                                        "+ {} {}",
                                        active.len() - 12,
                                        self.t("mods más", "more mods")
                                    ),
                                    MUTED,
                                ))
                            }),
                    ),
                );
        } else {
            body = body.child(
                pixel_panel().child(
                    pixel_box_body()
                        .gap_2()
                        .child(label(
                            match self.lang() {
                                Language::Es => format!(
                                    "Pulsa Actualizar para crear la instancia {} (Minecraft 26.4 + Fabric 0.20.1) en {active_name}.",
                                    crate::channel::DEFAULT_INSTANCE_ID
                                ),
                                Language::En => format!(
                                    "Click Update to create the {} instance (Minecraft 26.4 + Fabric 0.20.1) in {active_name}.",
                                    crate::channel::DEFAULT_INSTANCE_ID
                                ),
                            },
                            MUTED,
                        ))
                        .child(caption(
                            self.t(
                                "Tip: guarda una captura real del juego como banner.png junto al .exe o en la carpeta del launcher para usarla de fondo.",
                                "Tip: place a real in-game screenshot named banner.png beside the executable or in the launcher folder to use it as the hero background.",
                            ),
                            SUBTLE,
                        )),
                ),
            );
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(body)
            .child(self.play_strip(cx))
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
                    "Las notas de cada actualización publicada con Publish-Pack.ps1 aparecerán aquí.",
                    "Notes for each pack revision published via Publish-Pack.ps1 will appear here.",
                )
                .to_owned()
            });

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .bg(rgb(BG_MAIN))
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(section_title(
                        self.t("Notas de la actualización", "Patch Notes"),
                    ))
                    .child(
                        pixel_panel().child(
                            pixel_box_body()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(TEXT))
                                        .child(heading),
                                )
                                .child(label(changelog, MUTED)),
                        ),
                    ),
            )
            .child(self.play_strip(cx))
    }

    fn bridge_selector(&self, cx: &mut Context<Self>) -> Div {
        let active = self.active_launcher();
        let mut rows = div().flex().flex_col().gap_2();

        for kind in LauncherKind::ALL {
            let installed = self.detected.is_installed(kind);
            let is_active = active == Some(kind);
            let sub: String = match (kind, installed) {
                (LauncherKind::Prism, true) => {
                    let prefix = self.t("1 clic · entra directo", "1-click · direct launch");
                    if let Some(prism) = &self.detected.prism {
                        format!("{prefix} · {}", prism.instances_dir().display())
                    } else {
                        prefix.to_owned()
                    }
                }
                (LauncherKind::Official, true) => self
                    .t(
                        "Perfil aislado · abrir y pulsar Jugar",
                        "Isolated profile · open and click Play",
                    )
                    .to_owned(),
                (LauncherKind::CurseForge, true) => self
                    .t(
                        "Experimental · recomendado usar Prism u Oficial",
                        "Experimental · Prism or Official recommended",
                    )
                    .to_owned(),
                (_, false) => self.t("No instalado", "Not installed").to_owned(),
            };

            let path_tip = self
                .detected
                .display_path(kind)
                .unwrap_or_else(|| kind.download_url().to_owned());

            let row_id = SharedString::from(format!("bridge-{kind:?}"));
            let action_btn = if is_active {
                pixel_badge(self.t("ACTIVO", "ACTIVE"), GREEN_FACE)
            } else if installed {
                pixel_badge(self.t("USAR", "USE"), STONE_FACE)
            } else {
                pixel_badge(self.t("INSTALAR", "INSTALL"), 0x2f2f2f)
            };

            rows = rows.child(
                div()
                    .id(row_id)
                    .cursor_pointer()
                    .bg(rgb(if is_active { BG_ACTIVE_ROW } else { BG_MAIN }))
                    .border_1()
                    .border_color(rgb(if is_active {
                        ONLINE_DOT
                    } else {
                        PIXEL_OUTLINE
                    }))
                    .hover(move |s| {
                        s.bg(rgb(BG_HOVER))
                            .border_color(rgb(if is_active {
                                GREEN_BORDER_HOVER
                            } else {
                                HAIRLINE_HOVER
                            }))
                    })
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(path_tip.clone())).into())
                    .on_click(cx.listener(move |this, _, _, cx| this.select_launcher(kind, cx)))
                    .px_3()
                    .py_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .relative()
                                    .size(px(26.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(!installed, |el| el.opacity(0.45))
                                    .child(pixel_icon(kind.icon_asset(), 22.))
                                    .child(
                                        div()
                                            .absolute()
                                            .bottom_0()
                                            .right_0()
                                            .child(pixel_dot(if installed {
                                                ONLINE_DOT
                                            } else {
                                                SUBTLE
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(if installed {
                                                        TEXT
                                                    } else {
                                                        MUTED
                                                    }))
                                                    .child(kind.name()),
                                            )
                                            .when(kind.is_recommended(), |el| {
                                                el.child(pixel_badge(
                                                    self.t("RECOMENDADO", "RECOMMENDED"),
                                                    GREEN_FACE,
                                                ))
                                            }),
                                    )
                                    .child(caption(sub, if installed { MUTED } else { SUBTLE })),
                            ),
                    )
                    .child(action_btn),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(caption(
                        self.t(
                            "Launcher puente (requiere al menos 1 instalado)",
                            "Bridge launcher (requires at least 1 installed)",
                        ),
                        MUTED,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                pixel_button(
                                    "settings-locate-prism",
                                    self.t("Buscar Prism…", "Locate Prism…"),
                                    ButtonTone::Stone,
                                    Some("icons/folder.png"),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.browse_prism_executable(cx);
                                })),
                            )
                            .child(
                                pixel_button(
                                    "settings-locate-prism-data",
                                    self.t("Carpeta Prism…", "Prism data…"),
                                    ButtonTone::Stone,
                                    Some("icons/folder.png"),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.browse_prism_data_dir(cx);
                                })),
                            )
                            .child(
                                pixel_button(
                                    "settings-redetect",
                                    self.t("Re-detectar", "Re-detect"),
                                    ButtonTone::Stone,
                                    Some("icons/sync.png"),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.redetect_launchers(cx);
                                })),
                            ),
                    ),
            )
            .child(rows)
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> Div {
        let ram_row = RAM_PRESETS_GB
            .iter()
            .fold(div().flex().gap_2().flex_wrap(), |row, &gb| {
                let selected = self.settings.memory_gb == gb;
                row.child(
                    pixel_button(
                        SharedString::from(format!("ram-{gb}")),
                        format!("{gb} GB"),
                        if selected {
                            ButtonTone::Green
                        } else {
                            ButtonTone::Stone
                        },
                        None,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings.memory_gb = gb;
                        this.save_settings();
                        cx.notify();
                    })),
                )
            });

        let lang_row = div()
            .flex()
            .gap_2()
            .child(
                pixel_button(
                    "lang-es",
                    "Español",
                    if self.lang() == Language::Es {
                        ButtonTone::Green
                    } else {
                        ButtonTone::Stone
                    },
                    None,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings.language = Language::Es;
                    this.save_settings();
                    cx.notify();
                })),
            )
            .child(
                pixel_button(
                    "lang-en",
                    "English",
                    if self.lang() == Language::En {
                        ButtonTone::Green
                    } else {
                        ButtonTone::Stone
                    },
                    None,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings.language = Language::En;
                    this.save_settings();
                    cx.notify();
                })),
            );

        let left = pixel_panel().flex_1().min_w_0().child(
            pixel_box_body()
                .gap_4()
                .child(section_title(self.t("Ajustes", "Settings")))
                .child(self.bridge_selector(cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(caption(
                            self.t("Memoria RAM de la instancia", "Instance Memory (RAM)"),
                            MUTED,
                        ))
                        .child(ram_row),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(label(
                                    self.t("Entrar directo al servidor", "Auto-join server"),
                                    TEXT,
                                ))
                                .child(caption(
                                    self.t(
                                        "Conexión automática al abrir desde Prism (-s)",
                                        "Join the SMP server automatically via Prism (-s)",
                                    ),
                                    MUTED,
                                )),
                        )
                        .child(
                            pixel_button(
                                "toggle-autoconnect",
                                if self.settings.auto_connect {
                                    self.t("Activado", "On")
                                } else {
                                    self.t("Desactivado", "Off")
                                },
                                if self.settings.auto_connect {
                                    ButtonTone::Green
                                } else {
                                    ButtonTone::Stone
                                },
                                None,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.auto_connect = !this.settings.auto_connect;
                                this.save_settings();
                                cx.notify();
                            })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .flex_wrap()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(caption(self.t("Idioma", "Language"), MUTED))
                                .child(lang_row),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    pixel_button(
                                        "repair-pack",
                                        self.t("Verificar y reparar", "Verify & Repair"),
                                        ButtonTone::Stone,
                                        Some("icons/sync.png"),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sync_only(true, cx);
                                    })),
                                )
                                .child(
                                    pixel_button(
                                        "open-log",
                                        self.t("Último log", "Latest Log"),
                                        ButtonTone::Stone,
                                        Some("icons/news.png"),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_latest_log(cx);
                                    })),
                                ),
                        ),
                ),
        );

        let optionals = self
            .pack
            .as_ref()
            .map(Pack::optional_mods)
            .unwrap_or_default();
        let mut opt_body = pixel_box_body()
            .gap_3()
            .child(section_title(self.t("Mods opcionales", "Optional Mods")));

        if optionals.is_empty() {
            opt_body = opt_body.child(caption(
                self.t(
                    "No hay mods opcionales en el pack actual.",
                    "No optional mods in the current pack.",
                ),
                MUTED,
            ));
        } else {
            let mut list = div().flex().flex_col().gap_2();
            for (entry, meta) in optionals {
                let enabled = self.settings.is_optional_enabled(&meta.id, meta.default);
                let size_mb = (entry.size as f64 / 1_000_000.0).max(0.1);
                let id_for_click = meta.id.clone();
                let next_state = !enabled;
                list = list.child(
                    div()
                        .p_3()
                        .bg(rgb(BG_MAIN))
                        .border_2()
                        .border_color(rgb(PIXEL_OUTLINE))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(label(meta.label.clone(), TEXT))
                                .child(caption(format!("{size_mb:.1} MB"), SUBTLE)),
                        )
                        .child(
                            pixel_button(
                                SharedString::from(format!("opt-{}", meta.id)),
                                if enabled {
                                    self.t("Sí", "On")
                                } else {
                                    self.t("No", "Off")
                                },
                                if enabled {
                                    ButtonTone::Green
                                } else {
                                    ButtonTone::Stone
                                },
                                None,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings
                                    .set_optional_enabled(&id_for_click, next_state);
                                this.save_settings();
                                cx.notify();
                            })),
                        ),
                );
            }
            opt_body = opt_body.child(list);
        }

        let uninstall_controls = if self.confirm_uninstall {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(caption(
                    self.t(
                        "¿Confirmar? Se borrarán las instancias de Dreamsborne en Prism, Oficial y CurseForge, más este launcher.",
                        "Confirm? This removes Dreamsborne instances from Prism, Official, and CurseForge, plus this launcher.",
                    ),
                    WARN,
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            pixel_button(
                                "uninstall-confirm",
                                self.t("Sí, desinstalar", "Yes, uninstall"),
                                ButtonTone::Danger,
                                Some("icons/trash.png"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.uninstall_launcher(cx);
                            })),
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
            div().child(
                pixel_button(
                    "uninstall-request",
                    self.t("Desinstalar launcher", "Uninstall launcher"),
                    ButtonTone::Danger,
                    Some("icons/trash.png"),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_uninstall = true;
                    cx.notify();
                })),
            )
        };

        let uninstall_panel = pixel_panel().child(
            pixel_box_body()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT))
                        .child(self.t("Desinstalar Dreamsborne", "Uninstall Dreamsborne")),
                )
                .child(caption(
                    self.t(
                        "Elimina limpiamente este launcher, su caché y las instancias creadas en Prism, Minecraft Launcher y CurseForge. No toca tus otros perfiles ni cuentas.",
                        "Cleanly removes this launcher, its cache, and the Dreamsborne instances created in Prism, Minecraft Launcher, and CurseForge. Leaves other profiles and accounts untouched.",
                    ),
                    MUTED,
                ))
                .child(uninstall_controls),
        );

        let right = div()
            .w(px(300.))
            .flex_none()
            .flex()
            .flex_col()
            .gap_3()
            .child(pixel_panel().child(opt_body))
            .child(uninstall_panel);

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .bg(rgb(BG_MAIN))
                    .p_5()
                    .flex()
                    .items_start()
                    .gap_4()
                    .child(left)
                    .child(right),
            )
            .child(self.play_strip(cx))
    }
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
            Page::Installation => self.installation_page(cx),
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
                    .child(self.header(cx))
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
