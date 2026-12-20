//! Application state and the eframe shell.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, Margin, Pos2, Rect, RichText, Rounding, Ui, Vec2};
use wynd_core::config::AppConfig;
use wynd_core::ipc::{self, Request, Response as IpcResponse};
use wynd_core::metadata::MetaStats;
use wynd_core::net;
use wynd_core::service;
use wynd_core::types::ExportItem;

use crate::theme::*;
use crate::widgets;
use crate::worker::{self, PollState};

/// One row of the GUI access panel: who accessed, when, and how often.
/// Detailed per-operation events stay in the audit log / `logs stream`.
#[derive(Clone, Debug)]
pub(crate) struct ClientAccess {
    pub ip: String,
    pub last_ts: i64,
    pub visits: u64,
    pub denied: u64,
}

/// Upper bound on distinct client rows kept in the GUI access panel.
pub(crate) const ACCESS_CLIENT_CAP: usize = 200;

/// Environment hooks used by the unattended screenshot check.
pub const ENV_PAGE: &str = "WYND_GUI_PAGE";
pub const ENV_DIALOG: &str = "WYND_GUI_DIALOG";

#[derive(PartialEq, Clone, Copy)]
pub enum Page {
    Run,
    Config,
}

#[derive(Clone)]
pub struct ExportDraft {
    /// `Some(index)` when editing an existing export, plus the original
    /// export-path key used for the atomic update request.
    pub index: Option<usize>,
    /// Export path before editing (used to locate the row to update).
    pub original_export_path: Option<String>,
    pub local_path: String,
    pub export_path: String,
    pub read_write: bool,
    pub allow: String,
}

impl ExportDraft {
    pub fn blank() -> Self {
        Self {
            index: None,
            original_export_path: None,
            local_path: String::new(),
            export_path: String::new(),
            read_write: true,
            allow: String::new(),
        }
    }

    pub fn from_item(ex: &ExportItem, index: usize) -> Self {
        Self {
            index: Some(index),
            original_export_path: Some(ex.export_path.clone()),
            local_path: ex.local_path.clone(),
            export_path: ex.export_path.clone(),
            read_write: ex.read_write,
            allow: ex.allow_cidrs.join(", "),
        }
    }

    pub fn to_item(&self) -> ExportItem {
        let mut item = ExportItem::new(self.local_path.trim(), self.export_path.trim());
        item.read_write = self.read_write;
        item.allow_cidrs = self
            .allow
            .split([',', '，'])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        item
    }
}

#[derive(Clone)]
pub struct ExportDialog {
    pub draft: ExportDraft,
    /// Validation or daemon error shown inline inside the dialog.
    pub error: Option<String>,
}

#[derive(Clone)]
pub enum Dialog {
    None,
    About,
    Kill,
    Export(ExportDialog),
    DeleteExport { export_path: String },
    ClearMeta,
}

pub struct GuiApp {
    pub(crate) poll: Arc<PollState>,
    pub(crate) stop: Arc<AtomicBool>,

    pub(crate) page: Page,
    pub(crate) selected_ip: String,
    pub(crate) server_ips: Vec<String>,
    pub(crate) selected_export: Option<usize>,
    pub(crate) exports: Vec<ExportItem>,
    pub(crate) config: AppConfig,
    /// Don't overwrite GUI state with a polled remote config for a short
    /// window right after a local save (a poll may carry the pre-save value).
    pub(crate) last_local_save: Option<Instant>,

    pub(crate) access: Vec<ClientAccess>,
    pub(crate) logs_buf: worker::LogBuffer,
    pub(crate) meta_stats: Option<MetaStats>,
    /// Metadata usage is fetched once per session/page entry, not polled.
    pub(crate) meta_loaded: bool,

    pub(crate) error: Option<String>,
    pub(crate) toast: Option<(String, Instant)>,
    pub(crate) copied_until: Option<Instant>,
    /// Drives the transient "已自动保存" flash in the settings header.
    pub(crate) saved_until: Option<Instant>,
    pub(crate) dialog: Dialog,
    /// Key (title + body) of the InfoBar the user dismissed. A *different*
    /// banner (new error / changed state) shows again instead of staying
    /// hidden forever.
    pub(crate) info_dismissed: Option<String>,

    /// Edit buffers for the numeric rows (egui has no borderless spin box that
    /// matches the mockup, so ports are plain text fields committed on change).
    pub(crate) listen_port_buf: String,
    pub(crate) ipc_port_buf: String,
    pub(crate) mount_point_buf: String,
    pub(crate) mount_options_buf: String,

    /// System tray icon (created on the first frame, when the egui context is
    /// available; dropping it removes the taskbar notification icon).
    pub(crate) tray: Option<crate::tray::Tray>,
    pub(crate) tray_attempted: bool,
    /// A "退出并结束后台服务" request is waiting for the daemon to stop
    /// before the window/process closes.
    pub(crate) exit_pending: bool,
    /// True once we decided to actually close the viewport (bypasses the
    /// close-to-tray interception).
    pub(crate) exiting: bool,
}

impl GuiApp {
    pub fn new() -> Self {
        let poll = Arc::new(PollState::default());
        let stop = Arc::new(AtomicBool::new(false));
        // Opening the GUI is an explicit request for a daemon: clear any
        // previous intentional-stop marker so the poller auto-starts it.
        service::clear_clean_stop();
        worker::spawn_poller(Arc::clone(&poll), Arc::clone(&stop));
        let logs_buf = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
        worker::spawn_logs_thread(Arc::clone(&stop), Arc::clone(&logs_buf));

        let config = AppConfig::load_or_default();
        // Keep the logon autostart registry entry pointing at this install
        // when the user has it enabled (folders may have been moved).
        if config.daemon_autostart {
            let _ = service::sync_autostart(true);
        }
        let server_ips = net::server_ip_candidates();
        let selected_ip = server_ips
            .first()
            .cloned()
            .unwrap_or_else(|| "127.0.0.1".into());

        let page = match std::env::var(ENV_PAGE).as_deref() {
            Ok("config") => Page::Config,
            _ => Page::Run,
        };
        let dialog = match std::env::var(ENV_DIALOG).as_deref() {
            Ok("about") => Dialog::About,
            Ok("kill") => Dialog::Kill,
            Ok("export") => Dialog::Export(ExportDialog {
                draft: ExportDraft::blank(),
                error: None,
            }),
            Ok("delete") => {
                let path = config
                    .exports
                    .first()
                    .map(|e| e.export_path.clone())
                    .unwrap_or_else(|| "/share".into());
                Dialog::DeleteExport { export_path: path }
            }
            Ok("clearmeta") => Dialog::ClearMeta,
            _ => Dialog::None,
        };

        let listen_port_buf = config.listen_port.to_string();
        let ipc_port_buf = config.ipc_port.to_string();
        let mount_point_buf = config.mount_point.clone();
        let mount_options_buf = config.mount_options.clone();

        Self {
            poll,
            stop,
            page,
            selected_ip,
            server_ips,
            selected_export: None,
            exports: vec![],
            config,
            last_local_save: None,
            access: Vec::new(),
            logs_buf,
            meta_stats: None,
            meta_loaded: false,
            error: None,
            toast: None,
            copied_until: None,
            saved_until: None,
            dialog,
            info_dismissed: None,
            listen_port_buf,
            ipc_port_buf,
            mount_point_buf,
            mount_options_buf,
            tray: None,
            tray_attempted: false,
            exit_pending: false,
            exiting: false,
        }
    }

    pub(crate) fn pal(&self) -> Pal {
        Pal::from_theme(self.config.theme)
    }

    pub(crate) fn call(&mut self, req: &Request) -> Option<IpcResponse> {
        let port = ipc::client_port();
        match ipc::send_request(port, req) {
            Ok(r) => {
                if !matches!(r, IpcResponse::Error { .. }) {
                    self.error = None;
                }
                Some(r)
            }
            Err(e) => {
                self.error = Some(e.to_string());
                None
            }
        }
    }

    pub(crate) fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now() + Duration::from_millis(1800)));
    }

    pub(crate) fn copy(&mut self, ctx: &egui::Context, text: String) {
        ctx.output_mut(|o| o.copied_text = text);
        self.copied_until = Some(Instant::now() + Duration::from_secs(2));
    }

    /// Pull fresh status/exports/config from the poller snapshot.
    pub(crate) fn refresh_from_poll(&mut self, ctx: &egui::Context) {
        let snap = self.poll.status.lock().unwrap().clone();
        if let Some(snap) = &snap {
            if !snap.server_ips.is_empty() {
                self.server_ips = snap.server_ips.clone();
                if !self.server_ips.contains(&self.selected_ip) {
                    self.selected_ip = snap.server_ips[0].clone();
                }
            }
            if let Some(e) = &snap.error {
                self.error = Some(e.clone());
            }
        }
        self.exports = self.poll.exports.lock().unwrap().clone();
        if let Some(sel) = self.selected_export {
            if sel >= self.exports.len() {
                self.selected_export = None;
            }
        }

        // Remote config sync (e.g. `wynd export add` / config set):
        // adopt only when the user isn't typing and the poll isn't racing a
        // just-sent local save.
        if self
            .last_local_save
            .map(|t| t.elapsed() > Duration::from_millis(1300))
            .unwrap_or(true)
            && ctx.memory(|m| m.focused().is_none())
        {
            let remote = self.poll.config.lock().unwrap().clone();
            if let Some(remote) = remote {
                if remote != self.config {
                    self.config = remote.clone();
                    self.listen_port_buf = remote.listen_port.to_string();
                    self.ipc_port_buf = remote.ipc_port.to_string();
                    self.mount_point_buf = remote.mount_point.clone();
                    self.mount_options_buf = remote.mount_options.clone();
                }
            }
        }

        let stop_done = self.poll.stop_done.lock().unwrap().take();
        if let Some(res) = stop_done {
            match res {
                Ok(()) => {
                    if self.exit_pending {
                        // The daemon is gone; now it is safe to tear down the
                        // GUI process without leaving a half-stopped backend.
                        self.exiting = true;
                        self.exit_pending = false;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        self.toast("已结束后台服务");
                    }
                }
                Err(e) => {
                    self.exit_pending = false;
                    self.error = Some(e);
                }
            }
        }
    }

    pub(crate) fn drain_logs(&mut self) {
        let mut buf = self.logs_buf.lock().unwrap();
        if buf.is_empty() {
            return;
        }
        // Fold events into one row per client IP: clients doing bulk I/O
        // produce many write/read events, but the panel only answers "who
        // accessed". Full per-op detail stays in the audit log / CLI stream.
        for ev in buf.drain(..) {
            let denied = ev.result.starts_with("denied");
            if let Some(row) = self.access.iter_mut().find(|r| r.ip == ev.client_ip) {
                row.last_ts = row.last_ts.max(ev.ts);
                row.visits += 1;
                if denied {
                    row.denied += 1;
                }
            } else {
                self.access.push(ClientAccess {
                    ip: ev.client_ip,
                    last_ts: ev.ts,
                    visits: 1,
                    denied: u64::from(denied),
                });
            }
        }
        // Newest access first, so live updates stay visible at the top.
        self.access
            .sort_by(|a, b| b.last_ts.cmp(&a.last_ts).then_with(|| a.ip.cmp(&b.ip)));
        if self.access.len() > ACCESS_CLIENT_CAP {
            self.access.truncate(ACCESS_CLIENT_CAP);
        }
    }

    /// Persist the whole config through the daemon (which reloads exports too).
    /// Called on every control change — the design has no save button.
    ///
    /// NOTE: `ConfigSet` replaces the daemon's export table wholesale, so the
    /// local copy must be current before we send it. Mutating requests therefore
    /// go through [`Self::sync_exports`] first.
    pub(crate) fn save_config(&mut self) {
        // `ConfigSet` replaces the daemon's export table wholesale. Pull the
        // authoritative list first so a settings change made between two
        // polls cannot overwrite exports added/removed by the CLI.
        self.sync_exports();
        self.config.exports = self.exports.clone();
        self.last_local_save = Some(Instant::now());
        let cfg = self.config.clone();
        match self.call(&Request::ConfigSet { config: cfg }) {
            Some(IpcResponse::Ok) => {
                self.saved_until = Some(Instant::now() + Duration::from_millis(1500));
            }
            Some(IpcResponse::Error { message, .. }) => self.error = Some(message),
            _ => {}
        }
    }

    /// Apply an autostart toggle to the registry as well as config, reverting
    /// the switch if the registry write fails.
    pub(crate) fn set_daemon_autostart(&mut self, enabled: bool) {
        self.config.daemon_autostart = enabled;
        match service::set_autostart(enabled) {
            Ok(()) => {
                self.save_config();
                self.toast(if enabled {
                    "已开启开机自启（后台服务）"
                } else {
                    "已关闭开机自启"
                });
            }
            Err(e) => {
                self.config.daemon_autostart = !enabled;
                self.error = Some(e.to_string());
            }
        }
    }

    /// Pull the authoritative export list from the daemon.
    pub(crate) fn sync_exports(&mut self) {
        if let Some(IpcResponse::ExportList { exports }) = self.call(&Request::ExportList) {
            self.exports = exports;
            if let Some(sel) = self.selected_export {
                if sel >= self.exports.len() {
                    self.selected_export = None;
                }
            }
        }
    }

    pub(crate) fn connected(&self) -> bool {
        *self.poll.connected.lock().unwrap()
    }

    pub(crate) fn starting(&self) -> bool {
        self.poll.starting.load(Ordering::Relaxed)
    }

    pub(crate) fn killing(&self) -> bool {
        self.poll.killing.load(Ordering::Relaxed)
    }

    pub(crate) fn want_daemon(&self) -> bool {
        self.poll.want_daemon.load(Ordering::Relaxed)
    }

    pub(crate) fn last_poll_error(&self) -> Option<String> {
        self.poll.last_error.lock().unwrap().clone()
    }

    pub(crate) fn running(&self) -> bool {
        self.poll
            .status
            .lock()
            .unwrap()
            .as_ref()
            .map(|s| s.running)
            .unwrap_or(false)
    }

    pub(crate) fn status_snapshot(&self) -> Option<worker::StatusSnap> {
        self.poll.status.lock().unwrap().clone()
    }

    /// The export the mount command refers to: the selected row, else the first.
    pub(crate) fn command_export(&self) -> Option<&ExportItem> {
        self.selected_export
            .and_then(|i| self.exports.get(i))
            .or_else(|| self.exports.first())
    }

    /// Left-rail play/stop button. When the daemon isn't reachable this asks
    /// the worker to (re)spawn it and start the NFS service once ready.
    pub(crate) fn toggle_service(&mut self) {
        if self.connected() {
            let was_running = self.running();
            let req = if was_running {
                Request::DaemonStop
            } else {
                Request::DaemonStart
            };
            match self.call(&req) {
                Some(IpcResponse::Ok) => {
                    // Optimistically update the snapshot so the rail icon and
                    // status pill react in the same frame.
                    if let Some(s) = self.poll.status.lock().unwrap().as_mut() {
                        s.running = !was_running;
                    }
                    self.toast(if was_running {
                        "服务已停止"
                    } else {
                        "服务已启动"
                    });
                }
                Some(IpcResponse::Error { message, .. }) => self.error = Some(message),
                _ => {}
            }
        } else {
            service::clear_clean_stop();
            worker::request_service_start(&self.poll);
            self.toast("正在启动后台服务…");
        }
    }

    /// Confirm "退出应用并结束后台服务": stop the daemon asynchronously
    /// with escalation, then close the GUI once the stop reports back.
    pub(crate) fn shutdown_daemon(&mut self) {
        if self.exit_pending {
            return;
        }
        self.exit_pending = true;
        self.dialog = Dialog::None;
        worker::request_daemon_shutdown(&self.poll);
        self.toast("正在退出并结束后台服务…");
    }

    /// Hide the window to the taskbar notification area; the process, tray
    /// icon and backend daemon keep running.
    pub(crate) fn hide_to_tray(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    /// Restore and focus the window from a tray click.
    pub(crate) fn restore_from_tray(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    pub(crate) fn reload_exports_from_disk(&mut self) {
        match self.call(&Request::ReloadExports) {
            Some(IpcResponse::Config { config }) => {
                self.config = config;
                self.listen_port_buf = self.config.listen_port.to_string();
                self.ipc_port_buf = self.config.ipc_port.to_string();
                self.mount_point_buf = self.config.mount_point.clone();
                self.mount_options_buf = self.config.mount_options.clone();
                self.exports = self.config.exports.clone();
                self.selected_export = None;
                self.save_config();
                self.toast("已重载导出配置");
            }
            Some(IpcResponse::Error { message, .. }) => self.error = Some(message),
            _ => {}
        }
    }

    pub(crate) fn refresh_meta_stats(&mut self) {
        if let Some(IpcResponse::MetaStatsResponse { stats }) = self.call(&Request::MetaStats) {
            self.meta_stats = Some(stats);
        }
    }

    fn ui_toast(&mut self, ctx: &egui::Context, p: &Pal) {
        let Some((msg, until)) = self.toast.clone() else {
            return;
        };
        if Instant::now() >= until {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("toast"))
            .order(egui::Order::Tooltip)
            .fixed_pos(Pos2::new(screen.center().x, screen.bottom() - 28.0))
            .pivot(Align2::CENTER_BOTTOM)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(if p.dark {
                        Color32::from_rgb(0x3a, 0x3a, 0x3a)
                    } else {
                        Color32::from_rgb(0x2b, 0x2b, 0x2b)
                    })
                    .rounding(Rounding::same(R_CTL))
                    .inner_margin(Margin::symmetric(16.0, 9.0))
                    .show(ui, |ui| {
                        ui.label(RichText::new(msg).size(TYPE_SMALL).color(Color32::WHITE));
                    });
            });
    }
}

impl eframe::App for GuiApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop.store(true, Ordering::Relaxed);
        // Explicitly drop the tray icon so it disappears from the notification
        // area before the process exits.
        self.tray = None;
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let p = self.pal();
        apply_style(ctx, &p);
        if !self.tray_attempted {
            self.tray_attempted = true;
            // Created on the main/UI thread so the hidden tray window shares
            // winit's message pump.
            self.tray = crate::tray::Tray::new(ctx);
        }
        let tray_events = self.tray.as_ref().map(|t| t.drain()).unwrap_or_default();
        for ev in tray_events {
            match ev {
                crate::tray::TrayEvent::Show => self.restore_from_tray(ctx),
                // Hide the window but keep the GUI process and the daemon
                // running; the tray icon stays available.
                crate::tray::TrayEvent::Hide => self.hide_to_tray(ctx),
                crate::tray::TrayEvent::Quit => self.shutdown_daemon(),
            }
        }
        self.refresh_from_poll(ctx);
        self.drain_logs();
        ctx.request_repaint_after(Duration::from_millis(350));

        // Alt+F4 / taskbar "Close" on the custom-decorated window.
        if ctx.input(|i| i.viewport().close_requested())
            && !self.exiting
            && self.config.close_to_tray
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !self.exit_pending {
                self.hide_to_tray(ctx);
            }
        }

        if ctx.input(|i| i.key_pressed(egui::Key::F5)) && self.page == Page::Run {
            self.server_ips = net::server_ip_candidates();
            if !self.server_ips.contains(&self.selected_ip) {
                if let Some(ip) = self.server_ips.first() {
                    self.selected_ip = ip.clone();
                }
            }
            self.toast("已重新读取网卡 IP");
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !matches!(self.dialog, Dialog::None) {
            self.dialog = Dialog::None;
        }

        // Undecorated window: the title bar is ours, so are the resize edges.
        crate::shell::resize_handles(ctx);
        crate::shell::title_bar(self, ctx, &p);

        egui::SidePanel::left("rail")
            .exact_width(RAIL_W)
            .resizable(false)
            .frame(egui::Frame::none().fill(p.bg))
            .show(ctx, |ui| crate::shell::rail(self, ui, &p));

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(p.bg))
            .show(ctx, |ui| {
                // Explicit content box: the page must be able to compute the exact
                // height it has left, or the log card cannot fill it to the pixel.
                // Its width is capped and centred so maximising the window does
                // not stretch cards/tables into a warped, off-balance layout.
                let full = ui.max_rect().shrink2(Vec2::new(20.0, 16.0));
                let w = full.width().min(CONTENT_W);
                let x = full.center().x - w * 0.5;
                let rect =
                    Rect::from_min_max(Pos2::new(x, full.top()), Pos2::new(x + w, full.bottom()));
                let mut page = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                // egui strokes are centred on the rect edge; clipping exactly
                // at `rect` cut the left half of controls sitting flush on
                // the page edge (the NIC combo lost its left border).
                page.set_clip_rect(rect.expand(2.0));
                match self.page {
                    Page::Run => self.page_run(&mut page, &p),
                    Page::Config => self.page_config(&mut page, &p),
                }
            });

        self.ui_dialogs(ctx, &p);
        self.ui_toast(ctx, &p);
    }
}

/// Read-only text row used by dialogs.
pub(crate) fn kv_row(ui: &mut Ui, p: &Pal, k: &str, v: &str, last: bool) {
    let resp = egui::Frame::none()
        .inner_margin(Margin {
            left: 0.0,
            right: 0.0,
            top: 8.0,
            bottom: 8.0,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(k).size(TYPE_SMALL).color(p.text3));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(v).size(TYPE_MONO).monospace().color(p.text));
                });
            });
        });
    if !last {
        widgets::hairline_at(ui, p, resp.response.rect.bottom(), p.line2);
    }
}
