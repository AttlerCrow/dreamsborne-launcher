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

// Authentic dark-graphite + pixel-bevel game launcher palette.
const BG_DEEP: u32 = 0x131313;
const BG_MAIN: u32 = 0x1a1a1a;
const BG_BAR: u32 = 0x222222;
const BG_PANEL: u32 = 0x282828;
const BG_HOVER: u32 = 0x333333;
const BG_ACTIVE_ROW: u32 = 0x303030;

const PIXEL_OUTLINE: u32 = 0x0b0b0b;
const BORDER: u32 = 0x3a3a3a;
const BORDER_HOVER: u32 = 0xcfcfcf;

const STONE_FACE: u32 = 0x3c3c3c;
const STONE_FACE_HOVER: u32 = 0x4d4d4d;
const STONE_TOP: u32 = 0x5c5c5c;
const STONE_BOTTOM: u32 = 0x222222;

const GREEN_FACE: u32 = 0x3c8527;
const GREEN_FACE_HOVER: u32 = 0x4aa331;
const GREEN_TOP: u32 = 0x6ad14e;
const GREEN_BOTTOM: u32 = 0x205214;
const GREEN_BORDER_HOVER: u32 = 0x9cf584;

const TEXT: u32 = 0xf4f4f4;
const TEXT_SHADOW: u32 = 0x141414;
const GREEN_TEXT_SHADOW: u32 = 0x183d0e;
const MUTED: u32 = 0xababab;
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
            "icons/prism.png" => Some(include_bytes!("../assets/icons/prism.png")),
            "icons/smp.png" => Some(include_bytes!("../assets/icons/smp.png")),
            "icons/rpg.png" => Some(include_bytes!("../assets/icons/rpg.png")),
            "icons/news.png" => Some(include_bytes!("../assets/icons/news.png")),
            "icons/settings.png" => Some(include_bytes!("../assets/icons/settings.png")),
            "icons/folder.png" => Some(include_bytes!("../assets/icons/folder.png")),
            "icons/sync.png" => Some(include_bytes!("../assets/icons/sync.png")),
            _ => None,
        };
        Ok(bytes.map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(vec![
            "icons/prism.png".into(),
            "icons/smp.png".into(),
            "icons/rpg.png".into(),
            "icons/news.png".into(),
            "icons/settings.png".into(),
            "icons/folder.png".into(),
            "icons/sync.png".into(),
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

fn pixel_icon(asset: &'static str, size_px: f32) -> gpui::Img {
    img(asset).size(px(size_px)).flex_none()
}

fn pixel_dot(color: u32) -> Div {
    div()
        .size(px(9.))
        .border_1()
        .border_color(rgb(PIXEL_OUTLINE))
        .bg(rgb(color))
}

fn pixel_panel() -> Div {
    div()
        .border_2()
        .border_color(rgb(PIXEL_OUTLINE))
        .bg(rgb(BG_PANEL))
        .child(div().h(px(2.)).w_full().bg(rgb(0x363636)))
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

/// Authentic 3-layer pixel-art beveled button:
/// 2px black outer frame, 2px top bright bevel, 3px bottom shadow bevel, sharp 0px corners,
/// and crisp pixel outline + face brighten on hover.
fn pixel_button(
    id: impl Into<gpui::ElementId>,
    text: impl Into<SharedString>,
    green: bool,
    icon: Option<&'static str>,
) -> Stateful<Div> {
    let (face, hover_face, top, bottom, hover_border, shadow) = if green {
        (
            GREEN_FACE,
            GREEN_FACE_HOVER,
            GREEN_TOP,
            GREEN_BOTTOM,
            GREEN_BORDER_HOVER,
            GREEN_TEXT_SHADOW,
        )
    } else {
        (
            STONE_FACE,
            STONE_FACE_HOVER,
            STONE_TOP,
            STONE_BOTTOM,
            BORDER_HOVER,
            TEXT_SHADOW,
        )
    };
    let text_str: SharedString = text.into();

    div()
        .id(id)
        .tab_index(0)
        .cursor_pointer()
        .border_2()
        .border_color(rgb(PIXEL_OUTLINE))
        .bg(rgb(face))
        .hover(move |s| s.bg(rgb(hover_face)).border_color(rgb(hover_border)))
        .focus(|s| s.border_color(rgb(0xffffff)))
        .flex()
        .flex_col()
        .child(div().h(px(2.)).w_full().bg(rgb(top)))
        .child(
            div()
                .px_3()
                .py_1()
                .min_h(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .when_some(icon, |row, asset| row.child(pixel_icon(asset, 16.)))
                .child(shadow_text(text_str, 13., TEXT, shadow, 1.)),
        )
        .child(div().h(px(3.)).w_full().bg(rgb(bottom)))
}

/// Chunky signature pixel-art PLAY button (black 2px outer border, 2px top highlight,
/// 4px bottom bevel shadow, crisp pixel drop-shadow text, and bright emerald hover frame).
fn pixel_play_button(id: &'static str, text: &'static str, enabled: bool) -> Stateful<Div> {
    if enabled {
        div()
            .id(id)
            .tab_index(0)
            .cursor_pointer()
            .min_w(px(228.))
            .border_2()
            .border_color(rgb(PIXEL_OUTLINE))
            .bg(rgb(GREEN_FACE))
            .hover(|s| {
                s.bg(rgb(GREEN_FACE_HOVER))
                    .border_color(rgb(GREEN_BORDER_HOVER))
            })
            .focus(|s| s.border_color(rgb(0xffffff)))
            .flex()
            .flex_col()
            .child(div().h(px(3.)).w_full().bg(rgb(GREEN_TOP)))
            .child(
                div()
                    .h(px(40.))
                    .px_6()
                    .border_l_2()
                    .border_r_2()
                    .border_color(rgba(0x6ad14e44))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(shadow_text(text, 17., 0xffffff, GREEN_TEXT_SHADOW, 2.)),
            )
            .child(div().h(px(4.)).w_full().bg(rgb(GREEN_BOTTOM)))
    } else {
        div()
            .id(id)
            .min_w(px(228.))
            .border_2()
            .border_color(rgb(PIXEL_OUTLINE))
            .bg(rgb(0x2d2d2d))
            .flex()
            .flex_col()
            .child(div().h(px(2.)).w_full().bg(rgb(0x3d3d3d)))
            .child(
                div()
                    .h(px(41.))
                    .px_6()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(15.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(SUBTLE))
                    .child(text),
            )
            .child(div().h(px(4.)).w_full().bg(rgb(0x1b1b1b)))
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
        .h(px(52.))
        .pr_3()
        .flex()
        .items_center()
        .gap_3()
        .bg(if active {
            rgb(BG_ACTIVE_ROW)
        } else {
            rgba(0x00000000)
        })
        .border_b_2()
        .border_color(rgb(0x161616))
        .when(!dimmed && !active, |el| {
            el.hover(|s| s.bg(rgb(BG_HOVER)).border_color(rgb(BORDER)))
        })
        .child(
            div()
                .w(px(4.))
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
                .child(pixel_icon(icon_asset, 24.)),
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
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(rgb(if dimmed {
                            SUBTLE
                        } else if active {
                            TEXT
                        } else {
                            0xd8d8d8
                        }))
                        .child(title.into()),
                )
                .when_some(subtitle, |col, sub| col.child(caption(sub, SUBTLE))),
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
        .h(px(42.))
        .pr_3()
        .flex()
        .items_center()
        .gap_3()
        .bg(if active {
            rgb(BG_ACTIVE_ROW)
        } else {
            rgba(0x00000000)
        })
        .border_t_2()
        .border_color(rgb(0x161616))
        .when(!active, |el| el.hover(|s| s.bg(rgb(BG_HOVER))))
        .child(
            div()
                .w(px(4.))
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
                .text_sm()
                .font_weight(if active {
                    FontWeight::BOLD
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
            Some(_) => (ONLINE_DOT, self.t("Detectado · Abrir", "Detected · Open")),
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
            .border_b_2()
            .border_color(rgb(PIXEL_OUTLINE))
            .hover(|s| s.bg(rgb(BG_HOVER)))
            .on_click(cx.listener(|this, _, _, cx| this.open_prism(cx)))
            .child(
                div()
                    .relative()
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(pixel_icon("icons/prism.png", 26.))
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .right_0()
                            .child(pixel_dot(prism_dot)),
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
                            .child("Prism Launcher"),
                    )
                    .child(caption(prism_sub, MUTED)),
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
                    .child(top_prism)
                    .child(
                        sidebar_row(
                            "inst-smp",
                            "icons/smp.png",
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
                            "icons/settings.png",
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
                            "icons/folder.png",
                            self.t("Carpeta", "Folder"),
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
                            .border_2()
                            .border_color(rgb(PIXEL_OUTLINE))
                            .bg(rgb(0x1b1b1b))
                            .hover(|s| s.bg(rgb(BG_HOVER)).border_color(rgb(BORDER_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_ping(cx)))
                            .child(pixel_dot(ping_color))
                            .child(caption(ping_text, TEXT)),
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
                    pixel_button(
                        "retry-update",
                        self.t("Reintentar update", "Retry update"),
                        false,
                        None,
                    )
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(error.clone())).into())
                    .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
                )
            }
            Updates::Ready(update) => {
                let text = format!("{} v{}", self.t("Actualizar", "Update"), update.version());
                let control = pixel_button("apply-update", text, true, Some("icons/sync.png"));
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
            .min_h(px(230.))
            .w_full()
            .overflow_hidden()
            .bg(linear_gradient(
                180.,
                linear_color_stop(rgb(0x1e1e1e), 0.0),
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
                    linear_color_stop(rgba(0x131313e6), 0.0),
                    linear_color_stop(rgba(0x13131326), 0.8),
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
                .gap_3()
                .child(pixel_icon("icons/smp.png", 44.))
                .child(shadow_text("DREAMSBORNE SMP", 40., TEXT, PIXEL_OUTLINE, 3.))
                .child(
                    div()
                        .w(px(64.))
                        .h(px(4.))
                        .border_1()
                        .border_color(rgb(PIXEL_OUTLINE))
                        .bg(rgb(ONLINE_DOT)),
                )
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

        let cta = pixel_play_button("play-cta", cta_label, cta_enabled).when(cta_enabled, |btn| {
            btn.on_click(cx.listener(|this, _, _, cx| this.play(cx)))
        });

        let version_box = div()
            .px_3()
            .py_2()
            .bg(rgb(0x181818))
            .border_2()
            .border_color(rgb(PIXEL_OUTLINE))
            .flex()
            .items_center()
            .gap_3()
            .child(pixel_icon("icons/smp.png", 22.))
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
            .bg(rgb(BG_BAR))
            .border_t_2()
            .border_b_2()
            .border_color(rgb(PIXEL_OUTLINE))
            .flex()
            .flex_col()
            .child(div().h(px(2.)).w_full().bg(rgb(0x323232)))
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
                                pixel_button(
                                    "strip-sync",
                                    if self.refreshing_pack {
                                        self.t("Buscando…", "Checking…")
                                    } else {
                                        self.t("Actualizar", "Update")
                                    },
                                    false,
                                    Some("icons/sync.png"),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.sync_only(false, cx);
                                })),
                            ),
                    ),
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
                div()
                    .id("feed-install")
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .border_2()
                    .border_color(rgb(PIXEL_OUTLINE))
                    .bg(rgb(BG_PANEL))
                    .hover(|s| s.bg(rgb(BG_HOVER)).border_color(rgb(BORDER_HOVER)))
                    .flex()
                    .flex_col()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = Page::Installation;
                        cx.notify();
                    }))
                    .child(div().h(px(2.)).w_full().bg(rgb(0x3c3c3c)))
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
                    .border_2()
                    .border_color(rgb(PIXEL_OUTLINE))
                    .bg(rgb(BG_PANEL))
                    .hover(|s| s.bg(rgb(BG_HOVER)).border_color(rgb(BORDER_HOVER)))
                    .flex()
                    .flex_col()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = Page::News;
                        cx.notify();
                    }))
                    .child(div().h(px(2.)).w_full().bg(rgb(0x3c3c3c)))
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
                                pixel_button(
                                    "inst-repair",
                                    self.t("Verificar y reparar", "Verify & Repair"),
                                    true,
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
                                    false,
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
                            self.t(
                                "Pulsa Actualizar para crear la instancia Dreamsborne-SMP (Minecraft 26.3 + Fabric 0.20.0) en Prism Launcher.",
                                "Click Update to create the Dreamsborne-SMP instance (Minecraft 26.3 + Fabric 0.20.0) inside Prism Launcher.",
                            ),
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

    fn settings_page(&self, cx: &mut Context<Self>) -> Div {
        let ram_row = RAM_PRESETS_GB
            .iter()
            .fold(div().flex().gap_2().flex_wrap(), |row, &gb| {
                let selected = self.settings.memory_gb == gb;
                row.child(
                    pixel_button(
                        SharedString::from(format!("ram-{gb}")),
                        format!("{gb} GB"),
                        selected,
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
                pixel_button("lang-es", "Español", self.lang() == Language::Es, None)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.language = Language::Es;
                        this.save_settings();
                        cx.notify();
                    })),
            )
            .child(
                pixel_button("lang-en", "English", self.lang() == Language::En, None)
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

        let left = pixel_panel().flex_1().min_w_0().child(
            pixel_box_body()
                .gap_4()
                .child(section_title(self.t("Ajustes", "Settings")))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(caption(
                            self.t("Memoria RAM (Prism)", "Memory (Prism)"),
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
                                        "Conectar automáticamente al abrir desde Prism (-s)",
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
                                self.settings.auto_connect,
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
                                    pixel_button(
                                        "settings-redetect",
                                        self.t("Re-detectar Prism", "Re-detect Prism"),
                                        false,
                                        Some("icons/prism.png"),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.redetect_prism(cx);
                                    })),
                                )
                                .child(
                                    pixel_button(
                                        "repair-pack",
                                        self.t("Verificar y reparar", "Verify & Repair"),
                                        false,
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
                                        false,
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
        let mut right_body = pixel_box_body()
            .gap_3()
            .child(section_title(self.t("Mods opcionales", "Optional Mods")));

        if optionals.is_empty() {
            right_body = right_body.child(caption(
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
                                enabled,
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
            right_body = right_body.child(list);
        }

        let right = pixel_panel().w(px(300.)).flex_none().child(right_body);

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

pub fn launch_app(root: PathBuf, pack: Option<Pack>, settings: Settings) {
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
