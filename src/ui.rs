use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use gpui::{
    App, Context, Div, FontWeight, ObjectFit, Render, SharedString, Stateful, StyledImage, Window,
    div, img, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, rgba,
};

use crate::{
    game::{self, Progress},
    pack::Pack,
    prism::{self, PRISM_DOWNLOAD_URL, PrismInstallation},
    settings::{Language, RAM_PRESETS_GB, Settings},
    status::{self, ServerStatus},
    update::{self, ReadyUpdate},
};

// Sober neutral dark-graphite palette inspired by classic desktop game launchers.
const BG_DEEP: u32 = 0x141414;
const BG_MAIN: u32 = 0x181818;
const BG_BAR: u32 = 0x202020;
const BG_PANEL: u32 = 0x252525;
const BG_HOVER: u32 = 0x2f2f2f;
const BG_ACTIVE_ROW: u32 = 0x2d2d2d;
const BORDER: u32 = 0x353535;
const BORDER_SUBTLE: u32 = 0x2a2a2a;

const TEXT: u32 = 0xf2f2f2;
const MUTED: u32 = 0xa8a8a8;
const SUBTLE: u32 = 0x707070;

const ACCENT: u32 = 0x2f8a42;
const ACCENT_HOVER: u32 = 0x39a24f;
const ACCENT_TOP: u32 = 0x52bd68;
const ACCENT_BOTTOM: u32 = 0x1e5c2b;
const ONLINE_DOT: u32 = 0x45c460;
const WARN: u32 = 0xdba03b;
const ERROR: u32 = 0xe05d5d;

#[cfg(windows)]
const UI_FONT: &str = "Segoe UI";
#[cfg(target_os = "macos")]
const UI_FONT: &str = ".AppleSystemUIFont";
#[cfg(all(unix, not(target_os = "macos")))]
const UI_FONT: &str = "sans-serif";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Play,
    Installation,
    News,
    Settings,
}

#[derive(Default)]
enum Session {
    #[default]
    Idle,
    Working(String, Option<f32>),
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
    banner_path: Option<PathBuf>,
    pack: Option<Pack>,
    settings: Settings,
    prism: Option<PrismInstallation>,
    page: Page,
    session: Session,
    updates: Updates,
    ping: PingState,
    refreshing_pack: bool,
}

impl Launcher {
    pub fn new(
        root: PathBuf,
        pack: Option<Pack>,
        settings: Settings,
        cx: &mut Context<Self>,
    ) -> Self {
        let prism = prism::detect(
            settings.prism_exe.as_deref(),
            settings.prism_data_dir.as_deref(),
        );
        let banner_path = find_custom_banner(&root);
        let mut launcher = Self {
            root,
            banner_path,
            pack,
            settings,
            prism,
            page: Page::Play,
            session: Session::Idle,
            updates: Updates::Off,
            ping: PingState::Checking,
            refreshing_pack: false,
        };

        if update::enabled() {
            launcher.check_updates(cx);
        }
        if Pack::updates_enabled() {
            launcher.refresh_pack(cx);
        }
        launcher.refresh_ping(cx);
        launcher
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

    fn busy(&self) -> bool {
        matches!(self.session, Session::Working(..)) || matches!(self.updates, Updates::Applying)
    }

    fn save_settings(&mut self) {
        if let Err(error) = self.settings.save(&self.root) {
            self.session = Session::Failed(format!(
                "{}: {error}",
                self.t("No se pudieron guardar los ajustes", "Could not save settings")
            ));
        }
    }

    fn redetect_prism(&mut self, cx: &mut Context<Self>) {
        self.prism = prism::detect(
            self.settings.prism_exe.as_deref(),
            self.settings.prism_data_dir.as_deref(),
        );
        self.banner_path = find_custom_banner(&self.root);
        self.session = if self.prism.is_some() {
            Session::Notice(
                self.t("Prism Launcher detectado", "Prism Launcher detected")
                    .into(),
            )
        } else {
            Session::Failed(
                self.t(
                    "No se encontró Prism Launcher en este equipo",
                    "Prism Launcher was not found on this machine",
                )
                .into(),
            )
        };
        cx.notify();
    }

    fn open_prism(&mut self, cx: &mut Context<Self>) {
        let Some(prism) = &self.prism else {
            let _ = open::that_detached(PRISM_DOWNLOAD_URL);
            return;
        };
        if let Err(error) = prism.open_prism() {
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
                        view.pack = Some(pack);
                        if server_changed {
                            view.refresh_ping(cx);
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

    fn play(&mut self, cx: &mut Context<Self>) {
        if self.prism.is_none() {
            let _ = open::that_detached(PRISM_DOWNLOAD_URL);
            return;
        }
        if self.busy() {
            return;
        }
        let settings = self.settings.clone();
        let root = self.root.clone();
        self.session = Session::Working(
            self.t("Preparando instancia en Prism…", "Preparing Prism instance…")
                .into(),
            None,
        );
        cx.notify();

        let latest = Arc::new(Mutex::new(None));
        let send = latest.clone();
        let work = cx.background_spawn(async move {
            game::play_via_prism(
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
                    view.prism = prism::detect(
                        view.settings.prism_exe.as_deref(),
                        view.settings.prism_data_dir.as_deref(),
                    );
                    view.session = match result {
                        Ok(pack) => {
                            if let Some(pack) = pack {
                                view.pack = Some(pack);
                            }
                            Session::Notice(
                                view.t(
                                    "Instancia lanzada en Prism Launcher",
                                    "Instance launched in Prism Launcher",
                                )
                                .into(),
                            )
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
                        Ok((prism, pack)) => {
                            view.prism = Some(prism);
                            let notice = match pack {
                                Some(p) => {
                                    let rev = p.revision;
                                    view.pack = Some(p);
                                    match view.lang() {
                                        Language::Es => {
                                            format!("Instancia actualizada (rev. {rev})")
                                        }
                                        Language::En => format!("Instance updated (rev. {rev})"),
                                    }
                                }
                                None => view
                                    .t(
                                        "Instancia sincronizada en Prism",
                                        "Instance synced in Prism",
                                    )
                                    .to_owned(),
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
        let target = game::instance_folder(&self.settings)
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
        let Some(log) = game::latest_log_path(&self.settings) else {
            self.session = Session::Failed(
                self.t("No se encontró Prism Launcher", "Prism Launcher not found")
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

fn box_panel() -> Div {
    div()
        .rounded_sm()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(BG_PANEL))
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
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(TEXT))
        .child(value.into())
}

fn flat_button(id: impl Into<gpui::ElementId>, active: bool) -> Stateful<Div> {
    let (bg, hover, fg, border) = if active {
        (ACCENT, ACCENT_HOVER, TEXT, ACCENT_TOP)
    } else {
        (BG_PANEL, BG_HOVER, TEXT, BORDER)
    };
    div()
        .id(id)
        .tab_index(0)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .min_h(px(34.))
        .px_3()
        .py_1()
        .rounded_sm()
        .border_1()
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .border_color(rgb(border))
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .hover(move |style| style.bg(rgb(hover)))
        .focus(|style| style.border_color(rgb(TEXT)))
}

fn play_button(id: &'static str, text: &'static str, enabled: bool) -> Stateful<Div> {
    if enabled {
        div()
            .id(id)
            .tab_index(0)
            .cursor_pointer()
            .min_w(px(216.))
            .h(px(48.))
            .px_6()
            .rounded_sm()
            .bg(rgb(ACCENT))
            .border_t_2()
            .border_b_4()
            .border_l_1()
            .border_r_1()
            .border_color(rgb(ACCENT_BOTTOM))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(16.))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(0xffffff))
            .hover(|s| s.bg(rgb(ACCENT_HOVER)))
            .focus(|s| s.border_color(rgb(ACCENT_TOP)))
            .child(text)
    } else {
        div()
            .id(id)
            .min_w(px(216.))
            .h(px(48.))
            .px_6()
            .rounded_sm()
            .bg(rgb(0x2c2c2c))
            .border_1()
            .border_color(rgb(BORDER))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(15.))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(SUBTLE))
            .child(text)
    }
}

fn nav_tab(id: &'static str, text: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .h(px(32.))
        .px_2()
        .flex()
        .flex_col()
        .justify_between()
        .items_center()
        .child(div().h(px(2.)))
        .child(
            div()
                .text_sm()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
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
                    rgb(ACCENT_HOVER)
                } else {
                    rgba(0x00000000)
                }),
        )
        .hover(|s| s.text_color(rgb(TEXT)))
}

fn sidebar_row(
    id: &'static str,
    badge: &'static str,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    active: bool,
    dimmed: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .when(!dimmed, |el| el.cursor_pointer())
        .w_full()
        .h(px(48.))
        .pr_3()
        .flex()
        .items_center()
        .gap_3()
        .bg(if active {
            rgb(BG_ACTIVE_ROW)
        } else {
            rgba(0x00000000)
        })
        .border_b_1()
        .border_color(rgb(BORDER_SUBTLE))
        .when(!dimmed && !active, |el| el.hover(|s| s.bg(rgb(0x282828))))
        .child(
            div()
                .w(px(4.))
                .h_full()
                .bg(if active {
                    rgb(ACCENT_HOVER)
                } else {
                    rgba(0x00000000)
                }),
        )
        .child(
            div()
                .size(px(26.))
                .rounded_sm()
                .bg(rgb(if active { ACCENT } else { 0x2e2e2e }))
                .border_1()
                .border_color(rgb(if active { ACCENT_TOP } else { BORDER }))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(if dimmed { SUBTLE } else { TEXT }))
                .child(badge),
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
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(rgb(if dimmed {
                            SUBTLE
                        } else if active {
                            TEXT
                        } else {
                            0xd4d4d4
                        }))
                        .child(title.into()),
                )
                .when_some(subtitle, |col, sub| col.child(caption(sub, SUBTLE))),
        )
}

fn sidebar_footer_row(id: &'static str, text: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .w_full()
        .h(px(40.))
        .pr_3()
        .flex()
        .items_center()
        .gap_3()
        .bg(if active {
            rgb(BG_ACTIVE_ROW)
        } else {
            rgba(0x00000000)
        })
        .border_t_1()
        .border_color(rgb(BORDER_SUBTLE))
        .when(!active, |el| el.hover(|s| s.bg(rgb(0x282828))))
        .child(
            div()
                .w(px(4.))
                .h_full()
                .bg(if active {
                    rgb(ACCENT_HOVER)
                } else {
                    rgba(0x00000000)
                }),
        )
        .child(
            div()
                .text_sm()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(rgb(if active { TEXT } else { MUTED }))
                .child(text),
        )
}

impl Launcher {
    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let (prism_dot, prism_sub) = match &self.prism {
            Some(p) if p.instance_exists(&self.settings.prism_instance) => (
                ONLINE_DOT,
                self.t("Puente listo · Abrir", "Bridge ready · Open"),
            ),
            Some(_) => (
                ONLINE_DOT,
                self.t("Detectado · Abrir", "Detected · Open"),
            ),
            None => (
                WARN,
                self.t("No instalado · Descargar", "Not installed · Download"),
            ),
        };

        let top_prism = div()
            .id("sidebar-prism")
            .cursor_pointer()
            .w_full()
            .h(px(64.))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(rgb(BORDER))
            .hover(|s| s.bg(rgb(BG_HOVER)))
            .on_click(cx.listener(|this, _, _, cx| this.open_prism(cx)))
            .child(
                div()
                    .size(px(30.))
                    .rounded_sm()
                    .bg(rgb(0x2d2d2d))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(9.)).rounded_full().bg(rgb(prism_dot))),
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
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .child("Prism Launcher"),
                    )
                    .child(caption(prism_sub, MUTED)),
            );

        div()
            .w(px(218.))
            .flex_none()
            .h_full()
            .bg(rgb(BG_BAR))
            .border_r_1()
            .border_color(rgb(BORDER))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(top_prism)
                    .child(
                        sidebar_row(
                            "inst-smp",
                            "DS",
                            "Dreamsborne SMP",
                            Some(
                                self.pack
                                    .as_ref()
                                    .map(|p| format!("{} · Fabric {}", p.minecraft, p.fabric))
                                    .unwrap_or_else(|| "26.3 · Fabric".to_owned())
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
                        "DR",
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
                            self.t("Novedades", "Patch Notes"),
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
                            self.t("Ajustes", "Settings"),
                            self.page == Page::Settings,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page = Page::Settings;
                            cx.notify();
                        })),
                    )
                    .child(
                        sidebar_footer_row(
                            "side-folder",
                            self.t("Carpeta", "Folder"),
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.show_instance_folder(cx))),
                    )
                    .child(
                        div()
                            .h(px(30.))
                            .px_4()
                            .border_t_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(caption(concat!("v", env!("CARGO_PKG_VERSION")), SUBTLE))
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
            .border_b_1()
            .border_color(rgb(BORDER))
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
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(MUTED))
                            .child("DREAMSBORNE SMP"),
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
                    .child(self.update_controls(cx))
                    .child(
                        div()
                            .id("server-ping")
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_ping(cx)))
                            .child(div().size(px(7.)).rounded_full().bg(rgb(ping_color)))
                            .child(caption(ping_text, MUTED)),
                    ),
            )
    }

    fn update_controls(&self, cx: &mut Context<Self>) -> Div {
        let row = div().flex().items_center().gap_2();
        match &self.updates {
            Updates::Off | Updates::Current | Updates::Checking => row,
            Updates::Applying => row.child(caption(self.t("Reiniciando…", "Restarting…"), MUTED)),
            Updates::Failed(error) => {
                let error = error.clone();
                row.child(
                    flat_button("retry-update", false)
                        .min_h(px(28.))
                        .child(self.t("Reintentar update", "Retry update"))
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(error.clone())).into())
                        .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
                )
            }
            Updates::Ready(update) => {
                let text = format!("{} v{}", self.t("Actualizar", "Update"), update.version());
                let control = flat_button("apply-update", true).min_h(px(28.)).child(text);
                row.child(if self.busy() {
                    control.opacity(0.5)
                } else {
                    control.on_click(cx.listener(|this, _, _, cx| this.apply_update(cx)))
                })
            }
        }
    }

    fn play_page(&self, cx: &mut Context<Self>) -> Div {
        let subtitle = match &self.pack {
            Some(p) => format!(
                "Minecraft {} · Fabric {} · Rev. {}",
                p.minecraft, p.fabric, p.revision
            ),
            None => "Minecraft 26.3 · Fabric 0.20.0".to_owned(),
        };

        let mut banner = div()
            .relative()
            .flex_1()
            .min_h(px(240.))
            .w_full()
            .overflow_hidden()
            .bg(linear_gradient(
                180.,
                linear_color_stop(rgb(0x1b1b1b), 0.0),
                linear_color_stop(rgb(BG_DEEP), 1.0),
            ));

        if let Some(path) = &self.banner_path {
            banner = banner
                .child(
                    img(path.clone())
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                .child(div().absolute().inset_0().bg(linear_gradient(
                    0.,
                    linear_color_stop(rgba(0x141414e6), 0.0),
                    linear_color_stop(rgba(0x14141433), 0.8),
                )));
        }

        banner = banner.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .child(
                    div()
                        .text_size(px(42.))
                        .line_height(px(46.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT))
                        .child("DREAMSBORNE SMP"),
                )
                .child(div().w(px(56.)).h(px(3.)).bg(rgb(ACCENT_HOVER)))
                .child(label(subtitle, MUTED)),
        );

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(banner)
            .child(self.play_strip(cx))
            .child(self.lower_feed(cx))
    }

    fn play_strip(&self, cx: &mut Context<Self>) -> Div {
        let has_prism = self.prism.is_some();
        let needs_update = self
            .pack
            .as_ref()
            .is_some_and(|pack| pack.needs_update(&self.root));

        let (status_line, status_color, fraction) = match &self.session {
            Session::Working(line, fraction) => (line.clone(), TEXT, *fraction),
            Session::Failed(line) => (line.clone(), ERROR, None),
            Session::Notice(line) => (line.clone(), ONLINE_DOT, None),
            Session::Idle if !has_prism => (
                self.t("Instala Prism Launcher para jugar", "Install Prism Launcher to play")
                    .to_owned(),
                WARN,
                None,
            ),
            Session::Idle => (game::effective_server(self.pack.as_ref()), MUTED, None),
        };

        let (cta_label, cta_enabled) = match self.session {
            Session::Working(..) => (self.t("ACTUALIZANDO…", "UPDATING…"), false),
            _ if !has_prism => (self.t("INSTALAR PRISM", "INSTALL PRISM"), true),
            _ if needs_update => (self.t("ACTUALIZAR Y JUGAR", "UPDATE & PLAY"), true),
            _ => (self.t("JUGAR", "PLAY"), true),
        };

        let cta = play_button("play-cta", cta_label, cta_enabled).when(cta_enabled, |btn| {
            btn.on_click(cx.listener(|this, _, _, cx| this.play(cx)))
        });

        let version_box = div()
            .px_3()
            .py_2()
            .rounded_sm()
            .bg(rgb(BG_MAIN))
            .border_1()
            .border_color(rgb(BORDER))
            .flex()
            .flex_col()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT))
                    .child(self.settings.prism_instance.clone()),
            )
            .child(caption(status_line, status_color));

        div()
            .flex_none()
            .bg(rgb(BG_BAR))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(BORDER))
            .flex()
            .flex_col()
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
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .justify_end()
                            .items_center()
                            .gap_2()
                            .child(
                                flat_button("strip-sync", false)
                                    .h(px(40.))
                                    .child(if self.refreshing_pack {
                                        self.t("Buscando…", "Checking…")
                                    } else {
                                        self.t("Actualizar", "Update")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sync_only(false, cx);
                                    })),
                            ),
                    ),
            )
            .when_some(fraction, |strip, fraction| {
                strip.child(
                    div()
                        .h(px(3.))
                        .w_full()
                        .bg(rgb(BG_DEEP))
                        .child(
                            div()
                                .h_full()
                                .w(relative(fraction.clamp(0., 1.)))
                                .bg(rgb(ACCENT_HOVER)),
                        ),
                )
            })
    }

    fn lower_feed(&self, cx: &mut Context<Self>) -> Div {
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
            None => self
                .t(
                    "Instancia lista para sincronizar en Prism Launcher.",
                    "Instance ready to sync into Prism Launcher.",
                )
                .to_owned(),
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
            .bg(rgb(BG_MAIN))
            .px_5()
            .py_4()
            .flex()
            .gap_3()
            .child(
                box_panel()
                    .id("feed-install")
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_HOVER)))
                    .flex_1()
                    .min_w_0()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = Page::Installation;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .child(self.t("Instalación", "Installation")),
                    )
                    .child(caption(pack_summary, MUTED)),
            )
            .child(
                box_panel()
                    .id("feed-news")
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_HOVER)))
                    .flex_1()
                    .min_w_0()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = Page::News;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .child(self.t("Notas de la actualización", "Patch Notes")),
                    )
                    .child(caption(changelog, MUTED)),
            )
    }

    fn installation_page(&self, cx: &mut Context<Self>) -> Div {
        let folder_hint = game::instance_folder(&self.settings)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "PrismLauncher/instances/Dreamsborne-SMP".to_owned());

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
                            .child(caption(folder_hint, MUTED)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                flat_button("inst-repair", true)
                                    .child(self.t("Verificar y reparar", "Verify & Repair"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sync_only(true, cx);
                                    })),
                            )
                            .child(
                                flat_button("inst-log", false)
                                    .child(self.t("Último log", "Latest Log"))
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
                    box_panel()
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
                                    format!("{} · Fabric {} · Rev. {}", pack.minecraft, pack.fabric, pack.revision),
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
                )
                .child(
                    box_panel()
                        .flex_1()
                        .min_h_0()
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(caption(
                            format!("{} ({})", self.t("Mods activos", "Active mods"), active.len()),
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
                                            format!("{:.1} MB", (m.size as f64 / 1_000_000.0).max(0.1)),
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
                );
        } else {
            body = body.child(
                box_panel()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(label(
                        self.t(
                            "Pulsa Actualizar para crear la instancia Dreamsborne-SMP (Minecraft 26.3 + Fabric 0.20.0) en Prism Launcher.",
                            "Click Update to create the Dreamsborne-SMP instance (Minecraft 26.3 + Fabric 0.20.0) inside Prism Launcher.",
                        ),
                        MUTED,
                    ))
                    .child(caption(
                        self.t(
                            "Tip: si quieres poner una captura real del juego como fondo, guarda un archivo banner.png en la carpeta del launcher.",
                            "Tip: place a real in-game screenshot named banner.png in the launcher folder to use it as the hero background.",
                        ),
                        SUBTLE,
                    )),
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
            .map(|p| format!("Dreamsborne SMP · Rev. {}", p.revision))
            .unwrap_or_else(|| "Dreamsborne SMP".to_owned());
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
                        box_panel()
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT))
                                    .child(heading),
                            )
                            .child(label(changelog, MUTED)),
                    ),
            )
            .child(self.play_strip(cx))
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> Div {
        let ram_row = RAM_PRESETS_GB
            .iter()
            .fold(div().flex().gap_2().flex_wrap(), |row, &gb| {
                let selected = self.settings.memory_gb == gb;
                row.child(
                    flat_button(SharedString::from(format!("ram-{gb}")), selected)
                        .child(format!("{gb} GB"))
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
                flat_button("lang-es", self.lang() == Language::Es)
                    .child("Español")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.language = Language::Es;
                        this.save_settings();
                        cx.notify();
                    })),
            )
            .child(
                flat_button("lang-en", self.lang() == Language::En)
                    .child("English")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.language = Language::En;
                        this.save_settings();
                        cx.notify();
                    })),
            );

        let prism_path = self
            .prism
            .as_ref()
            .map(PrismInstallation::display_path)
            .unwrap_or_else(|| self.t("No detectado", "Not detected").to_owned());

        let left = box_panel()
            .flex_1()
            .min_w_0()
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(section_title(self.t("Ajustes", "Settings")))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(caption(self.t("Memoria RAM (Prism)", "Memory (Prism)"), MUTED))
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
                                    "Conectar automáticamente al abrir desde Prism (-s)",
                                    "Join the SMP server automatically via Prism (-s)",
                                ),
                                MUTED,
                            )),
                    )
                    .child(
                        flat_button("toggle-autoconnect", self.settings.auto_connect)
                            .child(if self.settings.auto_connect {
                                self.t("Activado", "On")
                            } else {
                                self.t("Desactivado", "Off")
                            })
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
                    .flex_col()
                    .gap_2()
                    .child(caption(self.t("Idioma", "Language"), MUTED))
                    .child(lang_row),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(caption("Prism Launcher", MUTED))
                    .child(caption(prism_path, SUBTLE))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                flat_button("settings-redetect", false)
                                    .child(self.t("Re-detectar Prism", "Re-detect Prism"))
                                    .on_click(cx.listener(|this, _, _, cx| this.redetect_prism(cx))),
                            )
                            .child(
                                flat_button("repair-pack", false)
                                    .child(self.t("Verificar y reparar", "Verify & Repair"))
                                    .on_click(cx.listener(|this, _, _, cx| this.sync_only(true, cx))),
                            )
                            .child(
                                flat_button("open-log", false)
                                    .child(self.t("Último log", "Latest Log"))
                                    .on_click(cx.listener(|this, _, _, cx| this.open_latest_log(cx))),
                            ),
                    ),
            );

        let optionals = self
            .pack
            .as_ref()
            .map(Pack::optional_mods)
            .unwrap_or_default();
        let mut right = box_panel()
            .w(px(300.))
            .flex_none()
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .child(section_title(self.t("Mods opcionales", "Optional Mods")));

        if optionals.is_empty() {
            right = right.child(caption(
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
                        .rounded_sm()
                        .bg(rgb(BG_MAIN))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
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
                            flat_button(SharedString::from(format!("opt-{}", meta.id)), enabled)
                                .min_h(px(28.))
                                .child(if enabled {
                                    self.t("Sí", "On")
                                } else {
                                    self.t("No", "Off")
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.settings
                                        .set_optional_enabled(&id_for_click, next_state);
                                    this.save_settings();
                                    cx.notify();
                                })),
                        ),
                );
            }
            right = right.child(list);
        }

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
        box_panel()
            .max_w(px(400.))
            .p_3()
            .child(label(self.0.clone(), TEXT))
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
                    .child(self.header(cx))
                    .child(content)
                    .child(
                        div()
                            .flex_none()
                            .py_1()
                            .px_4()
                            .bg(rgb(BG_DEEP))
                            .border_t_1()
                            .border_color(rgb(BORDER_SUBTLE))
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

pub fn launch_app(root: PathBuf, pack: Option<Pack>, settings: Settings) {
    gpui_platform::application().run(move |cx: &mut App| {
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
                    title: Some("Dreamsborne Launcher".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |_, cx| cx.new(|cx| Launcher::new(root, pack, settings, cx)),
        );
        if let Err(error) = result {
            eprintln!("No se pudo abrir Dreamsborne Launcher: {error:#}");
            cx.quit();
        } else {
            cx.activate(true);
        }
    });
}
