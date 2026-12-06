use std::{
    borrow::Cow,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use crust_core::authenticator::Account;
use gpui::{
    App, AssetSource, ClipboardItem, Context, Div, FontWeight, ObjectFit, Render, SharedString,
    Stateful, StyledImage, Window, div, img, linear_color_stop, linear_gradient, prelude::*, px,
    relative, rgb, rgba,
};
use tokio::sync::oneshot;

use crate::{
    account::{self, DeviceCode},
    game::{self, Progress},
    pack::Pack,
    settings::{Language, RAM_PRESETS_GB, Settings},
    status::{self, ServerStatus},
    update::{self, ReadyUpdate},
};

const BACKGROUND: u32 = 0x090e14;
const SURFACE: u32 = 0x121a24;
const SURFACE_ALT: u32 = 0x182330;
const BORDER: u32 = 0x283647;
const TEXT: u32 = 0xf4f7fa;
const MUTED: u32 = 0x9eb0c4;
const MINT: u32 = 0xbbf4cd;
const MINT_HOVER: u32 = 0xd7fee2;
const MINT_TEXT: u32 = 0x0f2619;
const ONLINE_GREEN: u32 = 0x56d98c;
const ERROR: u32 = 0xffa499;

#[cfg(windows)]
const UI_FONT: &str = "Segoe UI";
#[cfg(target_os = "macos")]
const UI_FONT: &str = ".AppleSystemUIFont";
#[cfg(all(unix, not(target_os = "macos")))]
const UI_FONT: &str = "sans-serif";

#[cfg(windows)]
const MONO_FONT: &str = "Consolas";
#[cfg(target_os = "macos")]
const MONO_FONT: &str = "Menlo";
#[cfg(all(unix, not(target_os = "macos")))]
const MONO_FONT: &str = "monospace";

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
enum Tab {
    Play,
    Settings,
}

enum Identity {
    Restoring,
    SignedOut,
    Connecting,
    Waiting(DeviceCode),
    SignedIn(Box<Account>),
    Failed(String),
}

#[derive(Default)]
enum Session {
    #[default]
    Idle,
    Working(String, Option<f32>),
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
    pack: Option<Pack>,
    settings: Settings,
    tab: Tab,
    identity: Identity,
    login_cancel: Option<oneshot::Sender<()>>,
    copied_code: bool,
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
        let mut launcher = Self {
            root,
            pack,
            settings,
            tab: Tab::Play,
            identity: Identity::Restoring,
            login_cancel: None,
            copied_code: false,
            session: Session::Idle,
            updates: Updates::Off,
            ping: PingState::Checking,
            refreshing_pack: false,
        };

        let account = cx.background_spawn(async { account::restore() });
        cx.spawn(async move |this, cx| {
            let restored = account.await;
            let _ = this.update(cx, |view, cx| view.finish_login(restored, cx));
        })
        .detach();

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
        matches!(self.session, Session::Working(..) | Session::Running)
            || matches!(self.updates, Updates::Applying)
    }

    fn save_settings(&mut self) {
        if let Err(error) = self.settings.save(&self.root) {
            self.session = Session::Failed(format!(
                "{}: {error}",
                self.t("No se pudieron guardar los ajustes", "Could not save settings")
            ));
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

    fn refresh_all(&mut self, cx: &mut Context<Self>) {
        if update::enabled() && !matches!(self.updates, Updates::Applying | Updates::Ready(_)) {
            self.check_updates(cx);
        }
        if Pack::updates_enabled() {
            self.refresh_pack(cx);
        }
        self.refresh_ping(cx);
    }

    fn finish_login(&mut self, result: Result<Option<Account>>, cx: &mut Context<Self>) {
        self.login_cancel = None;
        self.identity = match result {
            Ok(Some(account)) => Identity::SignedIn(Box::new(account)),
            Ok(None) => Identity::SignedOut,
            Err(error) => Identity::Failed(format!("{error:#}")),
        };
        cx.notify();
    }

    fn sign_in(&mut self, cx: &mut Context<Self>) {
        if self.busy() || !matches!(self.identity, Identity::SignedOut | Identity::Failed(_)) {
            return;
        }
        self.identity = Identity::Connecting;
        self.copied_code = false;
        let (cancel, cancelled) = oneshot::channel();
        self.login_cancel = Some(cancel);
        cx.notify();

        let (send, code) = async_channel::bounded(1);
        let work = cx.background_spawn(async move {
            account::sign_in(
                |code| {
                    let _ = send.send_blocking(code);
                },
                cancelled,
            )
        });
        cx.spawn(async move |this, cx| {
            if let Ok(device) = code.recv().await {
                let _ = this.update(cx, |view, cx| {
                    view.identity = Identity::Waiting(device);
                    cx.notify();
                });
            }
            let result = work.await;
            let _ = this.update(cx, |view, cx| view.finish_login(result, cx));
        })
        .detach();
    }

    fn cancel_login(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.login_cancel.take() {
            let _ = cancel.send(());
            self.identity = Identity::Connecting;
            cx.notify();
        }
    }

    fn sign_out(&mut self, cx: &mut Context<Self>) {
        if !self.busy() {
            self.finish_login(account::sign_out().map(|()| None), cx);
            self.session = Session::Idle;
        }
    }

    fn play(&mut self, cx: &mut Context<Self>) {
        let Identity::SignedIn(account) = &self.identity else {
            return;
        };
        if self.busy() {
            return;
        }
        let account = account.as_ref().clone();
        let settings = self.settings.clone();
        self.session = Session::Working(
            self.t("Verificando la sesión…", "Verifying session…").into(),
            None,
        );
        cx.notify();
        let root = self.root.clone();
        let latest = Arc::new(Mutex::new(None));
        let send = latest.clone();
        let work = cx.background_spawn(async move {
            game::play(
                &root,
                account,
                settings,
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
                    && let Some(progress) = progress.take()
                    && this
                        .update(cx, |view, cx| {
                            view.session = match progress {
                                Progress::Working(text, amount) => Session::Working(text, amount),
                                Progress::Running => Session::Running,
                            };
                            cx.notify();
                        })
                        .is_err()
                {
                    return;
                }
                let result = match done.try_recv() {
                    Ok(result) => result,
                    Err(async_channel::TryRecvError::Closed) => {
                        Err(anyhow::anyhow!("El proceso de inicio se interrumpió"))
                    }
                    Err(async_channel::TryRecvError::Empty) => {
                        executor.timer(Duration::from_millis(120)).await;
                        continue;
                    }
                };
                let _ = this.update(cx, |view, cx| {
                    view.session = match result {
                        Ok((account, pack)) => {
                            view.identity = Identity::SignedIn(Box::new(account));
                            view.pack = Some(pack);
                            Session::Idle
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

    fn repair_pack(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let root = self.root.clone();
        let settings = self.settings.clone();
        self.session = Session::Working(
            self.t("Verificando integridad del pack…", "Verifying pack integrity…")
                .into(),
            None,
        );
        cx.notify();

        let latest = Arc::new(Mutex::new(None));
        let send = latest.clone();
        let work = cx.background_spawn(async move {
            game::repair_pack(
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
                    && let Some(progress) = progress.take()
                    && this
                        .update(cx, |view, cx| {
                            if let Progress::Working(text, amount) = progress {
                                view.session = Session::Working(text, amount);
                                cx.notify();
                            }
                        })
                        .is_err()
                {
                    return;
                }
                let result = match done.try_recv() {
                    Ok(result) => result,
                    Err(async_channel::TryRecvError::Closed) => {
                        Err(anyhow::anyhow!("La reparación se interrumpió"))
                    }
                    Err(async_channel::TryRecvError::Empty) => {
                        executor.timer(Duration::from_millis(120)).await;
                        continue;
                    }
                };
                let _ = this.update(cx, |view, cx| {
                    view.session = match result {
                        Ok(pack) => {
                            let rev = pack.revision;
                            view.pack = Some(pack);
                            Session::Notice(match view.lang() {
                                Language::Es => format!("Pack verificado y sincronizado (rev. {rev})"),
                                Language::En => format!("Pack verified and synced (rev. {rev})"),
                            })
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

    fn show_folder(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = open::that_detached(&self.root) {
            self.session = Session::Failed(format!(
                "{}: {error}",
                self.t("No se pudo abrir la carpeta", "Could not open folder")
            ));
            cx.notify();
        }
    }

    fn open_latest_log(&mut self, cx: &mut Context<Self>) {
        let log = game::latest_log_path(&self.root);
        if !log.exists() {
            self.session = Session::Notice(
                self.t(
                    "Aún no existe latest.log (inicia Minecraft al menos una vez)",
                    "latest.log does not exist yet (launch Minecraft at least once)",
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

fn panel() -> Div {
    div()
        .rounded_lg()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(SURFACE))
}

fn text(value: impl Into<SharedString>, color: u32) -> Div {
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

fn heading(value: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(22.))
        .line_height(px(28.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(value.into())
}

fn pill(label: impl Into<SharedString>, dot_color: Option<u32>) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1()
        .rounded_full()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgba(0x121a24dd))
        .when_some(dot_color, |el, color| {
            el.child(div().size(px(8.)).rounded_full().bg(rgb(color)))
        })
        .child(caption(label, TEXT))
}

fn button(id: impl Into<gpui::ElementId>, primary: bool) -> Stateful<Div> {
    let (bg, hover, fg, border) = if primary {
        (MINT, MINT_HOVER, MINT_TEXT, MINT)
    } else {
        (SURFACE_ALT, 0x243447, TEXT, BORDER)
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
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .border_color(rgb(border))
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .hover(move |style| style.bg(rgb(hover)))
        .focus(|style| style.border_color(rgb(0xffffff)))
}

fn microsoft_mark() -> Div {
    let square = |color| div().size(px(7.)).bg(rgb(color));
    div()
        .flex()
        .flex_col()
        .gap(px(1.))
        .flex_none()
        .child(
            div()
                .flex()
                .gap(px(1.))
                .child(square(0xf05432))
                .child(square(0x80b941)),
        )
        .child(
            div()
                .flex()
                .gap(px(1.))
                .child(square(0x24a9e0))
                .child(square(0xffba0c)),
        )
}

impl Launcher {
    fn status_badge(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let (label, dot) = match &self.ping {
            PingState::Checking => (
                self.t("Comprobando servidor…", "Checking server…").to_owned(),
                MUTED,
            ),
            PingState::Online(info) => (
                format!(
                    "Online · {}/{} · {} ms",
                    info.online, info.max, info.latency_ms
                ),
                ONLINE_GREEN,
            ),
            PingState::Offline => (
                self.t("Servidor offline", "Server offline").to_owned(),
                ERROR,
            ),
        };
        div()
            .id("server-ping")
            .cursor_pointer()
            .child(pill(label, Some(dot)))
            .on_click(cx.listener(|this, _, _, cx| this.refresh_ping(cx)))
    }

    fn update_controls(&self, cx: &mut Context<Self>) -> Div {
        let row = div().flex().items_center().gap_2();
        match &self.updates {
            Updates::Off | Updates::Current => row,
            Updates::Checking => row.child(caption(
                self.t("Buscando actualización…", "Checking updates…"),
                MUTED,
            )),
            Updates::Applying => row.child(caption(self.t("Reiniciando…", "Restarting…"), MUTED)),
            Updates::Failed(error) => {
                let error = error.clone();
                row.child(
                    button("retry-update", false)
                        .child(self.t("Reintentar update", "Retry update"))
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(error.clone())).into())
                        .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
                )
            }
            Updates::Ready(update) => {
                let label = match self.lang() {
                    Language::Es => format!("Actualizar launcher v{}", update.version()),
                    Language::En => format!("Update launcher v{}", update.version()),
                };
                let control = button("apply-update", true).child(label);
                row.child(if self.busy() {
                    control.opacity(0.5)
                } else {
                    control.on_click(cx.listener(|this, _, _, cx| this.apply_update(cx)))
                })
            }
        }
    }

    fn account_panel(&self, cx: &mut Context<Self>) -> Div {
        let panel = panel()
            .w(px(320.))
            .flex_none()
            .flex()
            .flex_col()
            .p_5()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(microsoft_mark())
                    .child(text(
                        self.t("Cuenta de Microsoft", "Microsoft Account"),
                        MUTED,
                    )),
            );
        match &self.identity {
            Identity::SignedOut | Identity::Failed(_) => {
                let failed = match &self.identity {
                    Identity::Failed(error) => Some(error.clone()),
                    _ => None,
                };
                let missing_id = !account::has_client_id();
                panel
                    .child(heading(self.t("Inicia sesión", "Sign in")))
                    .child(text(
                        self.t(
                            "Usa tu cuenta Microsoft con Minecraft: Java Edition.",
                            "Sign in with your Microsoft account owning Minecraft: Java Edition.",
                        ),
                        MUTED,
                    ))
                    .child(
                        button("login", true)
                            .w_full()
                            .h(px(44.))
                            .child(self.t(
                                "Iniciar sesión con Microsoft",
                                "Sign in with Microsoft",
                            ))
                            .on_click(cx.listener(|this, _, _, cx| this.sign_in(cx))),
                    )
                    .when(missing_id && failed.is_none(), |panel| {
                        panel.child(caption(
                            self.t(
                                "Falta DREAMSBORNE_MSA_CLIENT_ID en esta compilación de prueba.",
                                "DREAMSBORNE_MSA_CLIENT_ID is not set in this dev build.",
                            ),
                            MUTED,
                        ))
                    })
                    .when_some(failed, |panel, error| panel.child(text(error, ERROR)))
            }
            Identity::Restoring | Identity::Connecting => {
                let label = if matches!(self.identity, Identity::Restoring) {
                    self.t("Verificando cuenta…", "Verifying account…")
                } else {
                    self.t("Conectando con Microsoft…", "Connecting to Microsoft…")
                };
                panel.child(heading(label))
            }
            Identity::Waiting(device) => {
                let code = device.code.clone();
                let url = device.url.clone();
                panel
                    .child(heading(self.t("Confirma el acceso", "Confirm sign-in")))
                    .child(text(
                        self.t(
                            "Completa el acceso en el navegador. Si Microsoft te pide un código, usa este:",
                            "Finish signing in using your browser. Enter this code if prompted:",
                        ),
                        MUTED,
                    ))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .rounded_md()
                            .p_2()
                            .bg(rgb(BACKGROUND))
                            .border_1()
                            .border_color(rgb(BORDER))
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_size(px(21.))
                                    .text_color(rgb(MINT))
                                    .child(device.code.clone()),
                            )
                            .child(
                                button("copy-code", false)
                                    .child(if self.copied_code {
                                        self.t("Copiado", "Copied")
                                    } else {
                                        self.t("Copiar", "Copy")
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            code.clone(),
                                        ));
                                        this.copied_code = true;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                button("open-login", false)
                                    .child(self.t("Abrir Microsoft", "Open Microsoft"))
                                    .on_click(move |_, _, _| {
                                        let _ = open::that_detached(&url);
                                    }),
                            )
                            .child(
                                button("cancel-login", false)
                                    .child(self.t("Cancelar", "Cancel"))
                                    .on_click(cx.listener(|this, _, _, cx| this.cancel_login(cx))),
                            ),
                    )
            }
            Identity::SignedIn(account) => panel
                .child(heading(account.name.clone()))
                .child(text(
                    self.t("Cuenta Microsoft verificada", "Verified Microsoft account"),
                    MINT,
                ))
                .child(
                    div()
                        .rounded_md()
                        .p_3()
                        .bg(rgb(BACKGROUND))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(caption(
                            format!("RAM: {} GB", self.settings.memory_gb),
                            MUTED,
                        ))
                        .child(caption(
                            format!(
                                "{}: {}",
                                self.t("Servidor", "Server"),
                                game::effective_server(self.pack.as_ref())
                            ),
                            MUTED,
                        )),
                )
                .when(!self.busy(), |panel| {
                    panel.child(
                        button("logout", false)
                            .child(self.t("Cerrar sesión", "Sign out"))
                            .on_click(cx.listener(|this, _, _, cx| this.sign_out(cx))),
                    )
                }),
        }
    }

    fn hero_panel(&self) -> Div {
        let rev_badge = self.pack.as_ref().map(|pack| {
            format!(
                "MC {} · Fabric {} · Rev. {}",
                pack.minecraft, pack.fabric, pack.revision
            )
        });
        let has_rp = self
            .pack
            .as_ref()
            .is_some_and(|pack| pack.resource_pack.is_some());
        let changelog = self
            .pack
            .as_ref()
            .and_then(|pack| pack.changelog.clone())
            .unwrap_or_else(|| {
                if self.pack.is_some() {
                    self.t(
                        "Pack sincronizado y verificado con firma Ed25519.",
                        "Pack synced and verified with Ed25519 signature.",
                    )
                    .to_owned()
                } else if Pack::updates_enabled() {
                    self.t(
                        "Consultando la última revisión del pack de Dreamsborne SMP…",
                        "Fetching the latest Dreamsborne SMP pack revision…",
                    )
                    .to_owned()
                } else {
                    self.t(
                        "Listo para conectar a tu servidor de actualizaciones HTTPS (DREAMSBORNE_PACK_MANIFEST_URL).",
                        "Ready to connect to your HTTPS pack server (DREAMSBORNE_PACK_MANIFEST_URL).",
                    )
                    .to_owned()
                }
            });

        panel()
            .relative()
            .flex_1()
            .min_w_0()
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
                linear_color_stop(rgba(0x090e14f8), 0.0),
                linear_color_stop(rgba(0x090e1440), 0.85),
            )))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .p_5()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .when_some(rev_badge, |row, badge| row.child(pill(badge, None)))
                    .when(has_rp, |row| {
                        row.child(pill(
                            self.t("Resource Pack integrado", "Built-in Resource Pack"),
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
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(44.))
                            .line_height(px(50.))
                            .font_weight(FontWeight::BOLD)
                            .child("Dreamsborne SMP"),
                    )
                    .child(
                        div()
                            .rounded_md()
                            .p_3()
                            .bg(rgba(0x0b1119cc))
                            .border_1()
                            .border_color(rgb(BORDER))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(caption(
                                self.t("Novedades del pack", "Pack changelog"),
                                MINT,
                            ))
                            .child(text(changelog, TEXT)),
                    ),
            )
    }

    fn settings_view(&self, cx: &mut Context<Self>) -> Div {
        let ram_row = RAM_PRESETS_GB.iter().fold(
            div().flex().gap_2().flex_wrap(),
            |row, &gb| {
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
            },
        );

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

        let left_card = panel()
            .flex_1()
            .min_w_0()
            .p_5()
            .flex()
            .flex_col()
            .gap_5()
            .child(heading(self.t("Ajustes generales", "General settings")))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(text(
                        self.t("Memoria RAM asignada a Minecraft", "Memory allocated to Minecraft"),
                        MUTED,
                    ))
                    .child(ram_row)
                    .child(caption(
                        self.t(
                            "Recomendado: 6 GB si usas Dreams-Shader.",
                            "Recommended: 6 GB when playing with Dreams-Shader.",
                        ),
                        MUTED,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(text(self.t("Idioma", "Language"), MUTED))
                    .child(lang_row),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(text(
                        self.t("Mantenimiento y soporte", "Maintenance & troubleshooting"),
                        MUTED,
                    ))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                button("repair-pack", false)
                                    .child(self.t("Verificar y reparar pack", "Verify & repair pack"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.repair_pack(cx);
                                    })),
                            )
                            .child(
                                button("open-log", false)
                                    .child(self.t("Abrir último log", "Open latest log"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_latest_log(cx);
                                    })),
                            )
                            .child(
                                button("settings-folder", false)
                                    .child(self.t("Carpeta de datos", "Data folder"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_folder(cx);
                                    })),
                            ),
                    ),
            );

        let optionals = self
            .pack
            .as_ref()
            .map(Pack::optional_mods)
            .unwrap_or_default();
        let mut right_card = panel()
            .w(px(360.))
            .flex_none()
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(heading(self.t("Mods opcionales", "Optional mods")))
            .child(text(
                self.t(
                    "Activa o desactiva extras como Flashback o herramientas de builder. Los cambios se aplican al pulsar Jugar.",
                    "Toggle extra mods such as Flashback or builder tools. Changes apply next time you launch.",
                ),
                MUTED,
            ));

        if optionals.is_empty() {
            right_card = right_card.child(
                div()
                    .rounded_md()
                    .p_3()
                    .bg(rgb(BACKGROUND))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(caption(
                        self.t(
                            "No hay mods opcionales declarados en el manifiesto actual.",
                            "No optional mods are declared in the current pack manifest.",
                        ),
                        MUTED,
                    )),
            );
        } else {
            let mut list = div().flex().flex_col().gap_2();
            for (entry, meta) in optionals {
                let enabled = self
                    .settings
                    .is_optional_enabled(&meta.id, meta.default);
                let size_mb = (entry.size as f64 / 1_000_000.0).max(0.1);
                let id_for_click = meta.id.clone();
                let next_state = !enabled;
                list = list.child(
                    div()
                        .rounded_md()
                        .p_3()
                        .bg(rgb(BACKGROUND))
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
                                .child(text(meta.label.clone(), TEXT))
                                .child(caption(format!("{size_mb:.1} MB"), MUTED)),
                        )
                        .child(
                            button(SharedString::from(format!("opt-{}", meta.id)), enabled)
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
            .gap_4()
            .child(left_card)
            .child(right_card)
    }

    fn play_bar(&self, cx: &mut Context<Self>) -> Div {
        let has_account = matches!(self.identity, Identity::SignedIn(_));
        let has_pack_source = self.pack.is_some() || Pack::updates_enabled();
        let can_play = has_account && has_pack_source && !self.busy();

        let (line, color, fraction) = match &self.session {
            Session::Working(line, fraction) => (line.clone(), TEXT, *fraction),
            Session::Failed(line) => (line.clone(), ERROR, None),
            Session::Notice(line) => (line.clone(), MINT, None),
            Session::Running => (
                self.t("Minecraft está abierto", "Minecraft is running")
                    .to_owned(),
                MINT,
                None,
            ),
            Session::Idle if !has_account => (
                self.t("Inicia sesión con Microsoft para jugar", "Sign in with Microsoft to play")
                    .to_owned(),
                MUTED,
                None,
            ),
            Session::Idle => (
                format!(
                    "{} · {}",
                    self.t("Servidor", "Server"),
                    game::effective_server(self.pack.as_ref())
                ),
                MUTED,
                None,
            ),
        };

        let needs_update = self
            .pack
            .as_ref()
            .is_some_and(|pack| pack.needs_update(&self.root));

        let play_label = match self.session {
            Session::Running => self.t("En juego", "Running"),
            Session::Working(..) => self.t("Preparando…", "Preparing…"),
            _ if has_account && needs_update => {
                self.t("Actualizar y jugar", "Update & Play")
            }
            _ => self.t("Jugar", "Play"),
        };

        let summary = match &self.pack {
            Some(pack) => {
                let active_count = pack.active_mods(&self.settings).len();
                let rp_tag = if pack.resource_pack.is_some() {
                    " · RP"
                } else {
                    ""
                };
                format!(
                    "Minecraft {} · Fabric {} · {} mods{rp_tag}",
                    pack.minecraft, pack.fabric, active_count
                )
            }
            None => self
                .t("Pack remoto pendiente de sincronización", "Remote pack pending sync")
                .to_owned(),
        };

        let play = if can_play {
            button("play", true)
                .h(px(48.))
                .min_w(px(164.))
                .child(play_label)
                .on_click(cx.listener(|this, _, _, cx| this.play(cx)))
                .into_any_element()
        } else {
            div()
                .h(px(48.))
                .min_w(px(164.))
                .px_4()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .bg(rgb(0x222e3b))
                .text_color(rgb(0x91a1b3))
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(play_label)
                .into_any_element()
        };

        let refresh_btn = button("refresh-all", false)
            .h(px(48.))
            .child(if self.refreshing_pack {
                self.t("Actualizando…", "Checking…")
            } else {
                self.t("Actualizar", "Check updates")
            })
            .on_click(cx.listener(|this, _, _, cx| this.refresh_all(cx)));

        panel()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .p_4()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_sm()
                            .child(summary),
                    )
                    .child(text(line, color))
                    .when_some(fraction, |status, fraction| {
                        status.child(
                            div()
                                .h(px(4.))
                                .w_full()
                                .rounded_full()
                                .bg(rgb(BORDER))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(fraction.clamp(0., 1.)))
                                        .rounded_full()
                                        .bg(rgb(MINT)),
                                ),
                        )
                    }),
            )
            .child(div().flex().items_center().gap_2().child(refresh_btn).child(play))
    }
}

struct Tooltip(String);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        panel()
            .max_w(px(420.))
            .p_3()
            .child(text(self.0.clone(), TEXT))
    }
}

impl Render for Launcher {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings_label = match self.tab {
            Tab::Play => self.t("Ajustes", "Settings"),
            Tab::Settings => self.t("Volver", "Back"),
        };

        div()
            .id("launcher")
            .size_full()
            .flex()
            .flex_col()
            .p_5()
            .gap_4()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .font_family(UI_FONT)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .h(px(36.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Dreamsborne SMP"),
                            )
                            .child(caption(concat!("v", env!("CARGO_PKG_VERSION")), MUTED))
                            .child(self.status_badge(cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.update_controls(cx))
                            .child(
                                button("toggle-settings", self.tab == Tab::Settings)
                                    .child(settings_label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.tab = match this.tab {
                                            Tab::Play => Tab::Settings,
                                            Tab::Settings => Tab::Play,
                                        };
                                        cx.notify();
                                    })),
                            )
                            .child(
                                button("folder", false)
                                    .child(self.t("Carpeta", "Folder"))
                                    .on_click(cx.listener(|this, _, _, cx| this.show_folder(cx))),
                            ),
                    ),
            )
            .child(match self.tab {
                Tab::Play => div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_4()
                    .child(self.hero_panel())
                    .child(self.account_panel(cx)),
                Tab::Settings => self.settings_view(cx),
            })
            .child(self.play_bar(cx))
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
            let bounds = gpui::Bounds::centered(None, gpui::size(px(1080.), px(640.)), cx);
            let result = cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                    window_min_size: Some(gpui::size(px(860.), px(580.))),
                    titlebar: Some(gpui::TitlebarOptions {
                        title: Some("Dreamsborne SMP Launcher".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |_, cx| cx.new(|cx| Launcher::new(root, pack, settings, cx)),
            );
            if let Err(error) = result {
                eprintln!("No se pudo abrir Dreamsborne SMP Launcher: {error:#}");
                cx.quit();
            } else {
                cx.activate(true);
            }
        });
}
