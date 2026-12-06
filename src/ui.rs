use std::{
    borrow::Cow,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use gpui::{
    App, AssetSource, Context, Div, FontWeight, ObjectFit, Render, SharedString, Stateful,
    StyledImage, Window, div, img, linear_color_stop, linear_gradient, prelude::*, px, relative,
    rgb, rgba,
};

use crate::{
    game::{self, Progress},
    pack::Pack,
    prism::{self, PRISM_DOWNLOAD_URL, PrismInstallation},
    settings::{Language, RAM_PRESETS_GB, Settings},
    status::{self, ServerStatus},
    update::{self, ReadyUpdate},
};

// Palette harmonized with assets/dreamsborne-valley.png (twilight slate + warm lantern gold).
const BG_CANVAS: u32 = 0x090c12;
const BG_SIDEBAR: u32 = 0x0d121a;
const BG_SURFACE: u32 = 0x121822;
const BG_SURFACE_HOVER: u32 = 0x1a2332;
const BG_DOCK: u32 = 0x0e141d;
const BORDER: u32 = 0x1f2a3a;
const BORDER_SUBTLE: u32 = 0x17202d;
const TEXT: u32 = 0xf3f6fb;
const MUTED: u32 = 0x8f9fb5;
const SUBTLE: u32 = 0x5f7087;
const GOLD: u32 = 0xeab354;
const GOLD_HOVER: u32 = 0xf7c772;
const GOLD_TEXT: u32 = 0x181105;
const ONLINE_GREEN: u32 = 0x4ade80;
const ERROR: u32 = 0xf87171;

#[cfg(windows)]
const UI_FONT: &str = "Segoe UI";
#[cfg(target_os = "macos")]
const UI_FONT: &str = ".AppleSystemUIFont";
#[cfg(all(unix, not(target_os = "macos")))]
const UI_FONT: &str = "sans-serif";

pub struct Art;

impl AssetSource for Art {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok((path == "dreamsborne-valley.png")
            .then(|| Cow::Borrowed(include_bytes!("../assets/dreamsborne-valley.png").as_slice())))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(vec!["dreamsborne-valley.png".into()])
    }
}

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
        let mut launcher = Self {
            root,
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
        self.session = if self.prism.is_some() {
            Session::Notice(
                self.t("Prism Launcher detectado correctamente", "Prism Launcher detected")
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
                self.t("Verificando y reparando instancia…", "Verifying and repairing instance…")
            } else {
                self.t("Actualizando instancia en Prism…", "Updating Prism instance…")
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
                                            format!("Instancia actualizada en Prism (rev. {rev})")
                                        }
                                        Language::En => {
                                            format!("Prism instance updated (rev. {rev})")
                                        }
                                    }
                                }
                                None => view
                                    .t(
                                        "Instancia configurada en Prism Launcher",
                                        "Instance configured in Prism Launcher",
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
                    "Aún no existe latest.log (inicia la instancia al menos una vez)",
                    "latest.log does not exist yet (launch the instance at least once)",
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

fn card() -> Div {
    div()
        .rounded_lg()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(BG_SURFACE))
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

fn title(value: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(20.))
        .line_height(px(26.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(TEXT))
        .child(value.into())
}

fn kicker(value: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.))
        .line_height(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(GOLD))
        .child(value.into())
}

fn pill(text: impl Into<SharedString>, dot_color: Option<u32>) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1()
        .rounded_full()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgba(0x0d121ae6))
        .when_some(dot_color, |el, color| {
            el.child(div().size(px(7.)).rounded_full().bg(rgb(color)))
        })
        .child(caption(text, TEXT))
}

fn button(id: impl Into<gpui::ElementId>, primary: bool) -> Stateful<Div> {
    let (bg, hover, fg, border) = if primary {
        (GOLD, GOLD_HOVER, GOLD_TEXT, GOLD)
    } else {
        (BG_SURFACE, BG_SURFACE_HOVER, TEXT, BORDER)
    };
    div()
        .id(id)
        .tab_index(0)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .min_h(px(36.))
        .px_4()
        .py_2()
        .rounded_md()
        .border_1()
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .border_color(rgb(border))
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .hover(move |style| style.bg(rgb(hover)))
        .focus(|style| style.border_color(rgb(TEXT)))
}

fn nav_tab(id: &'static str, text: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .h_full()
        .px_3()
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
                .h(px(2.))
                .w_full()
                .rounded_full()
                .bg(if active { rgb(GOLD) } else { rgba(0x00000000) }),
        )
        .hover(|s| s.text_color(rgb(TEXT)))
}

fn sidebar_item(
    id: &'static str,
    name: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    active: bool,
    dimmed: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .when(!dimmed, |el| el.cursor_pointer())
        .w_full()
        .px_3()
        .py_2()
        .rounded_md()
        .flex()
        .items_center()
        .gap_3()
        .bg(if active {
            rgb(0x161f2c)
        } else {
            rgba(0x00000000)
        })
        .when(!dimmed && !active, |el| el.hover(|s| s.bg(rgb(0x121924))))
        .child(
            div()
                .w(px(3.))
                .h(px(22.))
                .rounded_full()
                .bg(if active { rgb(GOLD) } else { rgba(0x00000000) }),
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
                            FontWeight::MEDIUM
                        })
                        .text_color(rgb(if dimmed {
                            SUBTLE
                        } else if active {
                            TEXT
                        } else {
                            MUTED
                        }))
                        .child(name.into()),
                )
                .when_some(subtitle, |col, sub| col.child(caption(sub, SUBTLE))),
        )
}

impl Launcher {
    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        div()
            .w(px(236.))
            .flex_none()
            .h_full()
            .bg(rgb(BG_SIDEBAR))
            .border_r_1()
            .border_color(rgb(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .p_3()
                    .child(self.sidebar_prism_card(cx))
                    .child(div().h(px(1.)).w_full().bg(rgb(BORDER_SUBTLE)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .px_3()
                                    .pb_1()
                                    .child(caption(self.t("INSTANCIAS", "INSTANCES"), SUBTLE)),
                            )
                            .child(
                                sidebar_item(
                                    "profile-smp",
                                    "Dreamsborne SMP",
                                    Some(
                                        self.pack
                                            .as_ref()
                                            .map(|p| {
                                                format!("Fabric {} · MC {}", p.fabric, p.minecraft)
                                            })
                                            .unwrap_or_else(|| "Fabric 0.20.0 · MC 26.3".to_owned())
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
                            .child(sidebar_item(
                                "profile-rpg",
                                "Dreamsborne RPG",
                                Some(self.t("Próximamente", "Coming soon").into()),
                                false,
                                true,
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .border_t_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        sidebar_item(
                            "side-news",
                            self.t("Novedades", "Patch Notes"),
                            None,
                            self.page == Page::News,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page = Page::News;
                            cx.notify();
                        })),
                    )
                    .child(
                        sidebar_item(
                            "side-settings",
                            self.t("Ajustes", "Settings"),
                            None,
                            self.page == Page::Settings,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page = Page::Settings;
                            cx.notify();
                        })),
                    )
                    .child(
                        sidebar_item(
                            "side-folder",
                            self.t("Abrir instancia", "Open Instance"),
                            None,
                            false,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.show_instance_folder(cx))),
                    )
                    .child(
                        div()
                            .pt_2()
                            .px_3()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(caption(concat!("v", env!("CARGO_PKG_VERSION")), SUBTLE))
                            .child(caption(format!("{} GB RAM", self.settings.memory_gb), SUBTLE)),
                    ),
            )
    }

    fn sidebar_prism_card(&self, cx: &mut Context<Self>) -> Div {
        match &self.prism {
            Some(prism) => {
                let exists = prism.instance_exists(&self.settings.prism_instance);
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(BG_SURFACE))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().size(px(8.)).rounded_full().bg(rgb(ONLINE_GREEN)))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT))
                                            .child("Prism Launcher"),
                                    ),
                            ),
                    )
                    .child(caption(
                        if exists {
                            self.t(
                                "Puente activo · Instancia lista",
                                "Bridge active · Instance ready",
                            )
                        } else {
                            self.t(
                                "Puente activo · Se creará al jugar",
                                "Bridge active · Created on play",
                            )
                        },
                        MUTED,
                    ))
                    .child(
                        button("side-open-prism", false)
                            .w_full()
                            .min_h(px(30.))
                            .py_1()
                            .child(self.t("Abrir Prism / Cuenta", "Open Prism / Account"))
                            .on_click(cx.listener(|this, _, _, cx| this.open_prism(cx))),
                    )
            }
            None => div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_md()
                .bg(rgb(BG_SURFACE))
                .border_1()
                .border_color(rgba(0xeab35488))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().size(px(8.)).rounded_full().bg(rgb(GOLD)))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT))
                                .child("Prism Launcher"),
                        ),
                )
                .child(caption(
                    self.t(
                        "Instala Prism Launcher para iniciar con tu cuenta Microsoft.",
                        "Install Prism Launcher to play with your Microsoft account.",
                    ),
                    MUTED,
                ))
                .child(
                    button("side-install-prism", true)
                        .w_full()
                        .min_h(px(32.))
                        .py_1()
                        .child(self.t("Descargar Prism", "Download Prism"))
                        .on_click(|_, _, _| {
                            let _ = open::that_detached(PRISM_DOWNLOAD_URL);
                        }),
                )
                .child(
                    button("side-redetect", false)
                        .w_full()
                        .min_h(px(28.))
                        .py_1()
                        .child(self.t("Re-detectar", "Re-detect"))
                        .on_click(cx.listener(|this, _, _, cx| this.redetect_prism(cx))),
                ),
        }
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> Div {
        let (ping_label, ping_dot) = match &self.ping {
            PingState::Checking => (self.t("Comprobando…", "Checking…").to_owned(), MUTED),
            PingState::Online(info) => (
                format!("Online · {}/{} · {} ms", info.online, info.max, info.latency_ms),
                ONLINE_GREEN,
            ),
            PingState::Offline => (self.t("Offline", "Offline").to_owned(), ERROR),
        };

        div()
            .h(px(48.))
            .flex_none()
            .px_6()
            .bg(rgb(BG_CANVAS))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        nav_tab("tab-play", self.t("Jugar", "Play"), self.page == Page::Play)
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
                            self.t("Novedades", "Patch Notes"),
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
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(self.update_controls(cx))
                    .child(
                        div()
                            .id("server-ping")
                            .cursor_pointer()
                            .child(pill(ping_label, Some(ping_dot)))
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_ping(cx))),
                    ),
            )
    }

    fn update_controls(&self, cx: &mut Context<Self>) -> Div {
        let row = div().flex().items_center().gap_2();
        match &self.updates {
            Updates::Off | Updates::Current => row,
            Updates::Checking => row.child(caption(
                self.t("Buscando update…", "Checking updates…"),
                SUBTLE,
            )),
            Updates::Applying => row.child(caption(self.t("Reiniciando…", "Restarting…"), GOLD)),
            Updates::Failed(error) => {
                let error = error.clone();
                row.child(
                    button("retry-update", false)
                        .min_h(px(30.))
                        .py_1()
                        .child(self.t("Reintentar update", "Retry update"))
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(error.clone())).into())
                        .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
                )
            }
            Updates::Ready(update) => {
                let text = format!("{} v{}", self.t("Actualizar", "Update"), update.version());
                let control = button("apply-update", true)
                    .min_h(px(30.))
                    .py_1()
                    .child(text);
                row.child(if self.busy() {
                    control.opacity(0.5)
                } else {
                    control.on_click(cx.listener(|this, _, _, cx| this.apply_update(cx)))
                })
            }
        }
    }

    fn play_page(&self, cx: &mut Context<Self>) -> Div {
        let rev_pill = self.pack.as_ref().map(|p| format!("Rev. {}", p.revision));
        let mc_line = self
            .pack
            .as_ref()
            .map(|p| format!("Minecraft {} · Fabric {}", p.minecraft, p.fabric))
            .unwrap_or_else(|| "Minecraft 26.3 · Fabric 0.20.0".to_owned());
        let has_rp = self
            .pack
            .as_ref()
            .is_some_and(|p| p.resource_pack.is_some());

        let hero = div()
            .relative()
            .flex_1()
            .min_h(px(260.))
            .w_full()
            .overflow_hidden()
            .child(
                img("dreamsborne-valley.png")
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
            .child(div().absolute().inset_0().bg(linear_gradient(
                0.,
                linear_color_stop(rgba(0x090c12f6), 0.0),
                linear_color_stop(rgba(0x090c1218), 0.68),
            )))
            .child(div().absolute().inset_0().bg(linear_gradient(
                90.,
                linear_color_stop(rgba(0x090c12cc), 0.0),
                linear_color_stop(rgba(0x090c1200), 0.55),
            )))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .p_5()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when_some(rev_pill, |row, tag| row.child(pill(tag, Some(GOLD))))
                    .when(has_rp, |row| {
                        row.child(pill(
                            self.t("Resource Pack listo", "Resource Pack Ready"),
                            Some(ONLINE_GREEN),
                        ))
                    }),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .px_6()
                    .pb_5()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(kicker("SURVIVAL INVITATIONAL"))
                    .child(
                        div()
                            .text_size(px(40.))
                            .line_height(px(44.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT))
                            .child("Dreamsborne SMP"),
                    )
                    .child(label(mc_line, MUTED)),
            );

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(hero)
            .child(self.action_dock(cx))
            .child(self.bottom_cards(cx))
    }

    fn action_dock(&self, cx: &mut Context<Self>) -> Div {
        let has_prism = self.prism.is_some();
        let needs_update = self
            .pack
            .as_ref()
            .is_some_and(|pack| pack.needs_update(&self.root));

        let (status_line, status_color, fraction) = match &self.session {
            Session::Working(line, fraction) => (line.clone(), TEXT, *fraction),
            Session::Failed(line) => (line.clone(), ERROR, None),
            Session::Notice(line) => (line.clone(), GOLD, None),
            Session::Idle if !has_prism => (
                self.t(
                    "Instala Prism Launcher para iniciar la instancia automáticamente",
                    "Install Prism Launcher to launch the instance automatically",
                )
                .to_owned(),
                GOLD,
                None,
            ),
            Session::Idle => (
                format!(
                    "{} · {}",
                    self.settings.prism_instance,
                    game::effective_server(self.pack.as_ref())
                ),
                MUTED,
                None,
            ),
        };

        let (cta_label, cta_enabled) = match self.session {
            Session::Working(..) => (self.t("SINCRONIZANDO…", "SYNCING…"), false),
            _ if !has_prism => (self.t("INSTALAR PRISM", "INSTALL PRISM"), true),
            _ if needs_update => (self.t("ACTUALIZAR Y JUGAR", "UPDATE & PLAY"), true),
            _ => (self.t("JUGAR", "PLAY"), true),
        };

        let cta = if cta_enabled {
            button("play-cta", true)
                .h(px(46.))
                .min_w(px(214.))
                .px_6()
                .child(cta_label)
                .on_click(cx.listener(|this, _, _, cx| this.play(cx)))
                .into_any_element()
        } else {
            div()
                .h(px(46.))
                .min_w(px(214.))
                .px_6()
                .rounded_md()
                .bg(rgb(BG_SURFACE))
                .border_1()
                .border_color(rgb(BORDER))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(SUBTLE))
                .child(cta_label)
                .into_any_element()
        };

        let sync_btn = button("dock-sync", false)
            .h(px(40.))
            .child(if self.refreshing_pack {
                self.t("Buscando…", "Checking…")
            } else {
                self.t("Actualizar instancia", "Sync Instance")
            })
            .on_click(cx.listener(|this, _, _, cx| this.sync_only(false, cx)));

        div()
            .flex_none()
            .bg(rgb(BG_DOCK))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .px_6()
            .py_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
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
                            .child(caption(
                                self.pack
                                    .as_ref()
                                    .map(|p| {
                                        format!(
                                            "{} · {} mods",
                                            self.t("Listo vía Prism Launcher", "Ready via Prism Launcher"),
                                            p.active_mods(&self.settings).len()
                                        )
                                    })
                                    .unwrap_or_else(|| {
                                        self.t("Puente Prism Launcher", "Prism Launcher Bridge")
                                            .to_owned()
                                    }),
                                TEXT,
                            ))
                            .child(caption(status_line, status_color)),
                    )
                    .child(cta)
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .justify_end()
                            .items_center()
                            .gap_2()
                            .child(sync_btn),
                    ),
            )
            .when_some(fraction, |dock, fraction| {
                dock.child(
                    div()
                        .h(px(3.))
                        .w_full()
                        .rounded_full()
                        .bg(rgb(BORDER))
                        .child(
                            div()
                                .h_full()
                                .w(relative(fraction.clamp(0., 1.)))
                                .rounded_full()
                                .bg(rgb(GOLD)),
                        ),
                )
            })
    }

    fn bottom_cards(&self, cx: &mut Context<Self>) -> Div {
        let server_value = match &self.ping {
            PingState::Online(info) => format!(
                "{} / {} {}",
                info.online,
                info.max,
                self.t("jugadores", "players")
            ),
            PingState::Checking => self.t("Consultando…", "Pinging…").to_owned(),
            PingState::Offline => self.t("Desconectado", "Offline").to_owned(),
        };
        let server_sub = game::effective_server(self.pack.as_ref());

        let pack_value = match &self.pack {
            Some(p) => format!(
                "{} mods{}",
                p.active_mods(&self.settings).len(),
                if p.resource_pack.is_some() {
                    " + Resource Pack"
                } else {
                    ""
                }
            ),
            None => self.settings.prism_instance.clone(),
        };
        let pack_sub = match &self.pack {
            Some(p) => format!("Rev. {} · {} GB RAM", p.revision, self.settings.memory_gb),
            None => format!(
                "{} · {} GB RAM",
                self.t("Instancia en Prism", "Prism instance"),
                self.settings.memory_gb
            ),
        };

        let changelog = self
            .pack
            .as_ref()
            .and_then(|p| p.changelog.clone())
            .unwrap_or_else(|| {
                self.t(
                    "Sincronización automática de mods, shaders, configs y RP en tu instancia de Prism.",
                    "Automatic sync of mods, shaders, configs, and RP directly into your Prism instance.",
                )
                .to_owned()
            });

        div()
            .flex_none()
            .px_6()
            .py_4()
            .flex()
            .gap_3()
            .child(
                card()
                    .flex_1()
                    .min_w_0()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(kicker(self.t("SERVIDOR", "SERVER")))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .child(server_value),
                    )
                    .child(caption(server_sub, MUTED)),
            )
            .child(
                card()
                    .id("card-pack")
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_SURFACE_HOVER)))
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
                    .child(kicker(self.t("INSTANCIA PRISM", "PRISM INSTANCE")))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .child(pack_value),
                    )
                    .child(caption(pack_sub, MUTED)),
            )
            .child(
                card()
                    .id("card-news")
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_SURFACE_HOVER)))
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
                    .child(kicker(self.t("ÚLTIMA REVISIÓN", "LATEST UPDATE")))
                    .child(caption(changelog, TEXT)),
            )
    }

    fn installation_page(&self, cx: &mut Context<Self>) -> Div {
        let mut content = div()
            .flex_1()
            .min_h_0()
            .p_6()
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
                            .gap_1()
                            .child(title(self.t("Instalación en Prism", "Prism Installation")))
                            .child(caption(
                                self.t(
                                    "Mods, Resource Pack, shaders y configs sincronizados en tu instancia de Prism Launcher.",
                                    "Mods, Resource Pack, shaders, and configs synced into your Prism Launcher instance.",
                                ),
                                MUTED,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                button("inst-repair", true)
                                    .child(self.t("Verificar y reparar", "Verify & Repair"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sync_only(true, cx);
                                    })),
                            )
                            .child(
                                button("inst-log", false)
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
                None => self
                    .t("Sin Resource Pack gestionado", "No managed Resource Pack")
                    .to_owned(),
            };
            content = content
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            card()
                                .flex_1()
                                .p_4()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(kicker("INSTANCIA"))
                                .child(label(
                                    format!(
                                        "{} · MC {} / Fabric {}",
                                        self.settings.prism_instance, pack.minecraft, pack.fabric
                                    ),
                                    TEXT,
                                ))
                                .child(caption(format!("Revisión {}", pack.revision), MUTED)),
                        )
                        .child(
                            card()
                                .flex_1()
                                .p_4()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(kicker("RESOURCE PACK"))
                                .child(label(rp_text, TEXT))
                                .child(caption(
                                    format!(
                                        "{} {}",
                                        pack.files.len(),
                                        self.t(
                                            "archivos de config/shaders",
                                            "config/shader files"
                                        )
                                    ),
                                    MUTED,
                                )),
                        ),
                )
                .child(
                    card()
                        .flex_1()
                        .min_h_0()
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(kicker(format!(
                            "{} ({})",
                            self.t("MODS ACTIVOS", "ACTIVE MODS"),
                            active.len()
                        )))
                        .child(active.iter().take(10).fold(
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
                        .when(active.len() > 10, |c| {
                            c.child(caption(
                                format!(
                                    "+ {} {}",
                                    active.len() - 10,
                                    self.t("mods más sincronizados", "more synced mods")
                                ),
                                MUTED,
                            ))
                        }),
                );
        } else {
            let folder_hint = game::instance_folder(&self.settings)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "PrismLauncher/instances/Dreamsborne-SMP".to_owned());
            content = content.child(
                card()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(kicker(self.t("RUTA DE INSTANCIA", "INSTANCE PATH")))
                    .child(label(folder_hint, TEXT))
                    .child(caption(
                        self.t(
                            "Todavía no hay un manifiesto remoto enlazado. Al pulsar Actualizar instancia se crea la base Minecraft 26.3 + Fabric 0.20.0 en Prism.",
                            "No remote manifest linked yet. Clicking Sync Instance creates the base Minecraft 26.3 + Fabric 0.20.0 instance in Prism.",
                        ),
                        MUTED,
                    )),
            );
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(content)
            .child(self.action_dock(cx))
    }

    fn news_page(&self, cx: &mut Context<Self>) -> Div {
        let rev_heading = self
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
                    "Cuando publiques nuevas revisiones con Publish-Pack.ps1, las notas del parche aparecerán aquí automáticamente.",
                    "Patch notes published via Publish-Pack.ps1 will appear here automatically.",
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
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(title(
                        self.t("Novedades y Notas del Parche", "News & Patch Notes"),
                    ))
                    .child(
                        card()
                            .p_5()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(kicker(rev_heading))
                            .child(label(changelog, TEXT)),
                    ),
            )
            .child(self.action_dock(cx))
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> Div {
        let ram_row = RAM_PRESETS_GB
            .iter()
            .fold(div().flex().gap_2().flex_wrap(), |row, &gb| {
                let selected = self.settings.memory_gb == gb;
                row.child(
                    button(SharedString::from(format!("ram-{gb}")), selected)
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
                button("lang-es", self.lang() == Language::Es)
                    .child("Español")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.language = Language::Es;
                        this.save_settings();
                        cx.notify();
                    })),
            )
            .child(
                button("lang-en", self.lang() == Language::En)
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
            .unwrap_or_else(|| {
                self.t("No detectado", "Not detected")
                    .to_owned()
            });

        let left_card = card()
            .flex_1()
            .min_w_0()
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(title(self.t("Ajustes generales", "General Settings")))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(kicker(self.t("MEMORIA RAM (PRISM)", "MEMORY ALLOCATION (PRISM)")))
                    .child(ram_row)
                    .child(caption(
                        self.t(
                            "Se aplica automáticamente en instance.cfg al sincronizar o jugar.",
                            "Automatically written to Prism's instance.cfg on sync or launch.",
                        ),
                        MUTED,
                    )),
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
                            .child(kicker(self.t("CONEXIÓN DIRECTA", "AUTO-JOIN SERVER")))
                            .child(caption(
                                self.t(
                                    "Conectar directamente al servidor SMP al abrir desde Prism (-s)",
                                    "Automatically join the SMP server when launching via Prism (-s)",
                                ),
                                MUTED,
                            )),
                    )
                    .child(
                        button("toggle-autoconnect", self.settings.auto_connect)
                            .min_h(px(30.))
                            .py_1()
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
                    .child(kicker(self.t("IDIOMA", "LANGUAGE")))
                    .child(lang_row),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(kicker("PRISM LAUNCHER"))
                    .child(caption(prism_path, MUTED))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                button("settings-redetect", false)
                                    .child(self.t("Re-detectar Prism", "Re-detect Prism"))
                                    .on_click(cx.listener(|this, _, _, cx| this.redetect_prism(cx))),
                            )
                            .child(
                                button("repair-pack", false)
                                    .child(self.t("Verificar y reparar", "Verify & Repair"))
                                    .on_click(cx.listener(|this, _, _, cx| this.sync_only(true, cx))),
                            )
                            .child(
                                button("open-log", false)
                                    .child(self.t("Abrir último log", "Open Latest Log"))
                                    .on_click(cx.listener(|this, _, _, cx| this.open_latest_log(cx))),
                            ),
                    ),
            );

        let optionals = self
            .pack
            .as_ref()
            .map(Pack::optional_mods)
            .unwrap_or_default();
        let mut right_card = card()
            .w(px(330.))
            .flex_none()
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(title(self.t("Mods opcionales", "Optional Mods")))
            .child(caption(
                self.t(
                    "Activa o desactiva extras como Flashback o herramientas de builder.",
                    "Toggle extra mods such as Flashback or builder utilities.",
                ),
                MUTED,
            ));

        if optionals.is_empty() {
            right_card = right_card.child(
                div()
                    .rounded_md()
                    .p_3()
                    .bg(rgb(BG_CANVAS))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(caption(
                        self.t(
                            "No hay mods opcionales en el manifiesto actual.",
                            "No optional mods in the current pack manifest.",
                        ),
                        MUTED,
                    )),
            );
        } else {
            let mut list = div().flex().flex_col().gap_2();
            for (entry, meta) in optionals {
                let enabled = self.settings.is_optional_enabled(&meta.id, meta.default);
                let size_mb = (entry.size as f64 / 1_000_000.0).max(0.1);
                let id_for_click = meta.id.clone();
                let next_state = !enabled;
                list = list.child(
                    div()
                        .rounded_md()
                        .p_3()
                        .bg(rgb(BG_CANVAS))
                        .border_1()
                        .border_color(rgb(BORDER))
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
                                .child(label(meta.label.clone(), TEXT))
                                .child(caption(format!("{size_mb:.1} MB"), SUBTLE)),
                        )
                        .child(
                            button(SharedString::from(format!("opt-{}", meta.id)), enabled)
                                .min_h(px(30.))
                                .py_1()
                                .child(if enabled {
                                    self.t("Activo", "On")
                                } else {
                                    self.t("Inactivo", "Off")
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
            right_card = right_card.child(list);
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
                    .p_6()
                    .flex()
                    .gap_4()
                    .child(left_card)
                    .child(right_card),
            )
            .child(self.action_dock(cx))
    }
}

struct Tooltip(String);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        card()
            .max_w(px(420.))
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
            .bg(rgb(BG_CANVAS))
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
                    .child(self.top_bar(cx))
                    .child(content)
                    .child(
                        div()
                            .flex_none()
                            .py_1()
                            .px_4()
                            .bg(rgb(BG_SIDEBAR))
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
    gpui_platform::application()
        .with_assets(Art)
        .run(move |cx: &mut App| {
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let bounds = gpui::Bounds::centered(None, gpui::size(px(1160.), px(680.)), cx);
            let result = cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                    window_min_size: Some(gpui::size(px(920.), px(600.))),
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
