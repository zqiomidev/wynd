//! Page 1 · 操作 — the high-frequency surface: NIC, share, sudo, one paste-ready
//! mount command, and the audit tail.

use eframe::egui::{
    self, Align, Align2, Color32, FontFamily, FontId, Layout, Margin, Pos2, Rect, RichText,
    Rounding, Sense, Stroke, Ui, Vec2,
};
use wynd_core::mount::{mount_command_line, with_port_options};
use wynd_core::net;
use wynd_core::paths;

use crate::app::GuiApp;
use crate::icons::{self, Icon};
use crate::theme::*;
use crate::widgets::{self, Kind};

/// Fixed terminal row height so the tail can be virtualised and still stick to
/// the bottom exactly like a mockup's flex column.
const TERM_ROW: f32 = 22.0;

impl GuiApp {
    pub(crate) fn page_run(&mut self, ui: &mut Ui, p: &Pal) {
        // Vertical rhythm is explicit here — egui's implicit item spacing would
        // add 6px after every widget and break the layout's exact margins.
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.horizontal(|ui| {
            ui.label(strong("操作").size(TYPE_PAGE).color(p.text));
            self.status_pill(ui, p);
        });
        ui.add_space(16.0);

        self.controls_row(ui, p);
        self.info_bar(ui, p);
        self.command_card(ui, p);
        ui.add_space(12.0);
        self.log_card(ui, p);
    }

    /// Status is encoded by the coloured dot + explicit text label, drawn as a
    /// pill so it reads at a glance. No extra check glyph next to 运行中 (it
    /// duplicated the dot and looked noisy).
    fn status_pill(&self, ui: &mut Ui, p: &Pal) {
        let connected = self.connected();
        let running = self.running();
        let (label, color) = if !connected {
            if self.killing() {
                ("正在结束", p.warn)
            } else if self.starting() {
                ("启动中", p.warn)
            } else if !self.want_daemon() || wynd_core::service::last_stop_clean() {
                ("已结束", p.warn)
            } else if self.last_poll_error().is_some() {
                ("连接失败", p.danger)
            } else {
                ("连接中", p.warn)
            }
        } else if running {
            ("运行中", p.ok)
        } else {
            ("已停止", p.text2)
        };

        const DOT: f32 = 10.0;
        const PAD_X: f32 = 12.0;
        const GAP: f32 = 9.0;
        const H: f32 = 30.0;
        let label_w = widgets::text_w_strong(ui, label, TYPE_BODY);
        let total = PAD_X * 2.0 + DOT + GAP + label_w;
        ui.add_space((ui.available_width() - total).max(0.0));

        let (rect, resp) = ui.allocate_exact_size(Vec2::new(total, H), Sense::hover());
        ui.painter()
            .rect_filled(rect, Rounding::same(H * 0.5), p.card);
        ui.painter()
            .rect_stroke(rect, Rounding::same(H * 0.5), Stroke::new(1.0_f32, p.line));

        let dot_c = Pos2::new(rect.left() + PAD_X + DOT * 0.5, rect.center().y);
        if connected && running {
            // 2s expanding ring, matching the mockup's @keyframes.
            let t = (ui.input(|i| i.time) as f32) % 2.0;
            let phase = t / 2.0;
            ui.painter().circle_stroke(
                dot_c,
                5.0 + 6.0 * phase,
                Stroke::new(1.4_f32, color.gamma_multiply(0.5 * (1.0 - phase))),
            );
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(50));
        }
        ui.painter().circle_filled(dot_c, DOT * 0.5, color);
        ui.painter().text(
            Pos2::new(dot_c.x + DOT * 0.5 + GAP, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::new(TYPE_BODY, strong_family()),
            color,
        );

        if let Some(s) = self.status_snapshot() {
            resp.on_hover_text(format!(
                "协议 {} · {} 个导出 · 监听端口 {} · 服务已运行 {} · 后台进程 PID {}（已运行 {}）",
                s.version,
                s.exports,
                s.listen_port,
                widgets::human_uptime(s.uptime_ms),
                s.pid,
                widgets::human_uptime(s.daemon_uptime_ms)
            ));
        } else if let Some(err) = self.last_poll_error() {
            resp.on_hover_text(err);
        }
    }

    fn controls_row(&mut self, ui: &mut Ui, p: &Pal) {
        // Width of the NIC picker; the share picker takes whatever is left so
        // the row ends flush with the content column instead of leaving a wide
        // empty strip on the right.
        const IP_W: f32 = 240.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            // ip combo + gap + refresh button + block gap + horizontal spacing
            let dir_w = (ui.available_width() - IP_W - 72.0).max(240.0);

            // -- 网卡 ------------------------------------------------------
            ui.vertical(|ui| {
                label(ui, p, "网卡");
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let current = self.selected_ip.clone();
                    let mut ip = current.clone();
                    widgets::combo(ui, p, "ip_sel", IP_W, &current, |ui| {
                        for cand in &self.server_ips {
                            ui.selectable_value(&mut ip, cand.clone(), cand.clone());
                        }
                    });
                    if ip != self.selected_ip {
                        self.selected_ip = ip;
                    }
                    if widgets::icon_button(ui, p, Icon::Refresh)
                        .on_hover_text("重新读取网卡 IP (F5)")
                        .clicked()
                    {
                        self.server_ips = net::server_ip_candidates();
                        if !self.server_ips.contains(&self.selected_ip) {
                            if let Some(first) = self.server_ips.first() {
                                self.selected_ip = first.clone();
                            }
                        }
                        self.toast("已重新读取网卡 IP");
                    }
                });
            });
            ui.add_space(16.0);

            // -- Windows 共享目录（单选）----------------------------------
            ui.vertical(|ui| {
                label(ui, p, "Windows 共享目录");
                let current_idx = self.selected_export.filter(|i| *i < self.exports.len()).or(
                    if self.exports.is_empty() {
                        None
                    } else {
                        Some(0)
                    },
                );
                let text = current_idx
                    .and_then(|i| self.exports.get(i))
                    .map(|e| e.local_path.clone())
                    .unwrap_or_default();
                let mut pick = current_idx;
                let shown = if self.exports.is_empty() {
                    "未配置".to_string()
                } else {
                    // Paths are shown from the root/drive, with a trailing
                    // ellipsis when too long for the control.
                    widgets::elide_end_px(ui, &text, dir_w - 46.0, TYPE_CTL, false)
                };
                widgets::combo(ui, p, "dir_sel", dir_w, &shown, |ui| {
                    for (i, ex) in self.exports.iter().enumerate() {
                        let item = format!(
                            "{}  ·  {}",
                            ex.export_path,
                            widgets::elide_end_px(
                                ui,
                                &ex.local_path,
                                dir_w - 90.0,
                                TYPE_CTL,
                                false
                            )
                        );
                        if ui.selectable_label(pick == Some(i), item).clicked() {
                            pick = Some(i);
                        }
                    }
                    if self.exports.is_empty() {
                        ui.label(RichText::new("请先在配置页添加导出").size(TYPE_SMALL));
                    }
                });
                if pick != self.selected_export {
                    self.selected_export = pick;
                }
            });
        });
        ui.add_space(16.0);
    }

    fn info_bar(&mut self, ui: &mut Ui, p: &Pal) {
        struct Banner {
            key: String,
            title: String,
            body: String,
            fg: Color32,
            bg: Color32,
            line: Color32,
        }
        let banner: Option<Banner> = if !self.connected() {
            if self.killing() {
                Some(Banner {
                    key: "killing".into(),
                    title: "正在结束".into(),
                    body: "正在结束后台服务进程并刷写权限元数据…".into(),
                    fg: p.warn,
                    bg: p.warn_bg,
                    line: p.warn_line,
                })
            } else if self.starting() {
                Some(Banner {
                    key: "starting".into(),
                    title: "启动中".into(),
                    body: "正在自动拉起后台服务，就绪后即可操作…".into(),
                    fg: p.accent,
                    bg: p.accent_soft,
                    line: p.accent.gamma_multiply(0.35),
                })
            } else if !self.want_daemon() || wynd_core::service::last_stop_clean() {
                Some(Banner {
                    key: "killed".into(),
                    title: "后台服务已结束".into(),
                    body: "NFS 共享已停止。点击左下角启动按钮可重新启动后台服务与 NFS 服务。"
                        .into(),
                    fg: p.warn,
                    bg: p.warn_bg,
                    line: p.warn_line,
                })
            } else if let Some(err) = self.last_poll_error() {
                Some(Banner {
                    key: format!("connect|{}", err),
                    title: "连接失败".into(),
                    body: err,
                    fg: p.danger,
                    bg: p.danger_soft,
                    line: p.danger.gamma_multiply(0.45),
                })
            } else {
                // Tiny window before the poller sets `starting`: treat as
                // connecting, never flash a red error at startup.
                Some(Banner {
                    key: "connecting".into(),
                    title: "启动中".into(),
                    body: "正在连接后台服务…".into(),
                    fg: p.accent,
                    bg: p.accent_soft,
                    line: p.accent.gamma_multiply(0.35),
                })
            }
        } else if let Some(err) = &self.error {
            Some(Banner {
                key: format!("error|{}", err),
                title: "操作失败".into(),
                body: err.clone(),
                fg: p.danger,
                bg: p.danger_soft,
                line: p.danger.gamma_multiply(0.45),
            })
        } else if !self.running() {
            Some(Banner {
                key: "stopped".into(),
                title: "服务已停止".into(),
                body: "客户端此时无法挂载。用左下角按钮启动服务。".into(),
                fg: p.warn,
                bg: p.warn_bg,
                line: p.warn_line,
            })
        } else if self.exports.is_empty() {
            Some(Banner {
                key: "noexports".into(),
                title: "尚未配置导出目录".into(),
                body: "先在「配置 → 共享与权限」里添加一项。".into(),
                fg: p.warn,
                bg: p.warn_bg,
                line: p.warn_line,
            })
        } else {
            self.exports
                .iter()
                .find(|e| !std::path::Path::new(&e.local_path).exists())
                .map(|missing| Banner {
                    key: format!("missing|{}", missing.local_path),
                    title: "导出目录不存在".into(),
                    body: format!("{} 不存在，请检查导出配置。", missing.local_path),
                    fg: p.warn,
                    bg: p.warn_bg,
                    line: p.warn_line,
                })
        };
        let Some(b) = banner else {
            // Banner disappeared: forget any dismissal so the same state
            // shows up again next time it occurs.
            self.info_dismissed = None;
            return;
        };
        if self.info_dismissed.as_deref() == Some(b.key.as_str()) {
            return;
        }
        self.info_dismissed = None;

        let mut dismiss = false;
        egui::Frame::none()
            .fill(b.bg)
            .stroke(Stroke::new(1.0_f32, b.line))
            .rounding(Rounding::same(R_CTL))
            .inner_margin(Margin {
                left: 12.0,
                right: 8.0,
                top: 10.0,
                bottom: 10.0,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    icons::icon(ui, Icon::Warn, 18.0, b.fg, 1.8);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter().rect_filled(r, Rounding::same(R_CTL), p.wash());
                        }
                        icons::icon_at(
                            ui,
                            Icon::Close,
                            Rect::from_center_size(r.center(), Vec2::splat(15.0)),
                            p.text2,
                            1.7,
                        );
                        if resp.clicked() {
                            dismiss = true;
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            ui.label(strong(&b.title).size(13.5).color(p.text));
                            ui.add(
                                egui::Label::new(RichText::new(&b.body).size(13.5).color(p.text))
                                    .wrap(),
                            );
                        });
                    });
                });
            });
        if dismiss {
            self.info_dismissed = Some(b.key);
        }
        ui.add_space(14.0);
    }

    fn command_card(&mut self, ui: &mut Ui, p: &Pal) {
        let mut copy_clicked = false;
        let has_export = self.command_export().is_some();
        widgets::card(p).show(ui, |ui| {
            widgets::card_head(ui, p, "挂载命令", |ui| {
                let mut sudo = self.config.client_sudo;
                if widgets::toggle(ui, p, &mut sudo).clicked() {
                    self.config.client_sudo = sudo;
                    self.save_config();
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new("客户端挂载需要 sudo")
                        .size(TYPE_SMALL)
                        .color(p.text2),
                );
            });
            widgets::card_body(
                ui,
                p,
                Margin {
                    left: 14.0,
                    right: 14.0,
                    top: 12.0,
                    bottom: 12.0,
                },
                |ui| {
                    if !has_export {
                        egui::Frame::none()
                            .fill(TERM_BG)
                            .rounding(Rounding::same(R_CTL))
                            .inner_margin(Margin::symmetric(14.0, 13.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new("还没有导出项，请先在「配置」页添加。")
                                        .font(FontId::new(TYPE_CODE, FontFamily::Monospace))
                                        .color(TERM_EMPTY),
                                );
                            });
                        return;
                    }
                    let cmd = self.build_command();
                    let block = egui::Frame::none()
                        .fill(TERM_BG)
                        .rounding(Rounding::same(R_CTL))
                        .inner_margin(Margin {
                            left: 14.0,
                            right: 86.0,
                            top: 12.0,
                            bottom: 13.0,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let wrap = ui.available_width().max(120.0);
                            ui.add(
                                egui::Label::new(command_job(&cmd, wrap))
                                    .wrap_mode(egui::TextWrapMode::Wrap),
                            );
                        });

                    // Copy button floats at the block's top-right (9px inset).
                    let rect = block.response.rect;
                    let btn = Rect::from_min_size(
                        Pos2::new(rect.right() - 9.0 - 68.0, rect.top() + 9.0),
                        Vec2::new(68.0, 28.0),
                    );
                    let done = self
                        .copied_until
                        .is_some_and(|t| t > std::time::Instant::now());
                    let resp = ui.interact(btn, egui::Id::new("copy_cmd"), Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let (fg, bg, border) = if done {
                        (
                            TERM_OK,
                            Color32::from_rgb(0x1f, 0x1f, 0x1f),
                            Color32::from_rgb(0x2f, 0x5c, 0x2b),
                        )
                    } else if resp.hovered() {
                        (
                            Color32::WHITE,
                            Color32::from_rgb(0x2b, 0x2b, 0x2b),
                            Color32::from_rgb(0x3a, 0x3a, 0x3a),
                        )
                    } else {
                        (
                            TERM_TEXT,
                            Color32::from_rgb(0x1f, 0x1f, 0x1f),
                            Color32::from_rgb(0x3a, 0x3a, 0x3a),
                        )
                    };
                    ui.painter()
                        .rect(btn, Rounding::same(R_CTL), bg, Stroke::new(1.0_f32, border));
                    ui.painter().text(
                        btn.center(),
                        Align2::CENTER_CENTER,
                        if done { "已复制" } else { "复制" },
                        FontId::new(TYPE_SMALL, FontFamily::Proportional),
                        fg,
                    );
                    if resp.clicked() {
                        copy_clicked = true;
                    }
                },
            );
        });
        if copy_clicked {
            let ctx = ui.ctx().clone();
            let cmd = self.build_command();
            self.copy(&ctx, cmd);
            self.toast("已复制到剪贴板");
        }
    }

    fn build_command(&self) -> String {
        let export = self
            .command_export()
            .map(|e| e.export_path.clone())
            .unwrap_or_else(|| "/share".into());
        let opts = with_port_options(&self.config.mount_options, self.config.listen_port);
        mount_command_line(
            &self.selected_ip,
            &export,
            &self.config.mount_point,
            &opts,
            self.config.client_sudo,
        )
    }

    fn log_card(&mut self, ui: &mut Ui, p: &Pal) {
        let mut clear = false;
        let mut export = false;
        let has_logs = !self.access.is_empty();
        // The card owns every pixel the page has left: derive the terminal height
        // from the page bottom instead of guessing at nested available heights.
        let page_bottom = ui.max_rect().bottom();
        widgets::card(p).show(ui, |ui| {
            widgets::card_head(ui, p, "访问日志", |ui| {
                if widgets::button_sized_enabled(
                    ui,
                    p,
                    "清空",
                    Kind::Ghost,
                    has_logs,
                    true,
                    52.0,
                    BTN_SM_H,
                )
                .clicked()
                {
                    clear = true;
                }
                if widgets::button_sized_enabled(
                    ui,
                    p,
                    "导出",
                    Kind::Ghost,
                    has_logs,
                    true,
                    52.0,
                    BTN_SM_H,
                )
                .clicked()
                {
                    export = true;
                }
            });
            egui::Frame::none()
                .inner_margin(Margin {
                    left: 10.0,
                    right: 10.0,
                    top: 10.0,
                    bottom: 10.0,
                })
                .show(ui, |ui| {
                    let term_top = ui.cursor().top();
                    let h = (page_bottom - 1.0 - 10.0 - term_top).max(120.0);
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
                    ui.painter()
                        .rect_filled(rect, Rounding::same(R_CTL), TERM_BG);

                    let inner = rect.shrink2(Vec2::new(12.0, 10.0));
                    let n = self.access.len();
                    if n == 0 {
                        // No placeholder: an idle terminal is simply empty.
                        return;
                    }

                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(inner)
                            .layout(Layout::top_down(Align::Min)),
                    );
                    child.set_clip_rect(inner);
                    child.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    terminal_scroll_style(&mut child);

                    let rows_fit = ((inner.height() / TERM_ROW).floor() as usize).max(1);
                    if n <= rows_fit {
                        for row in &self.access {
                            access_row(&mut child, row);
                        }
                    } else {
                        let view_h = rows_fit as f32 * TERM_ROW;
                        // Newest access is first, so the default top offset
                        // always shows live updates without scrolling.
                        egui::ScrollArea::vertical()
                            .id_salt("access_log")
                            .max_height(view_h)
                            .auto_shrink([false, false])
                            .show_rows(&mut child, TERM_ROW, n, |ui, range| {
                                for i in range {
                                    access_row(ui, &self.access[i]);
                                }
                            });
                    }
                });
        });
        if clear {
            let _ = self.call(&wynd_core::ipc::Request::LogsClear);
            self.access.clear();
            self.logs_buf.lock().unwrap().clear();
            self.toast("日志已清空");
        }
        if export {
            let src = paths::logs_dir().join("audit.log");
            let dst = paths::logs_dir().join(format!(
                "audit-export-{}.log",
                chrono::Local::now().format("%Y%m%d-%H%M%S")
            ));
            match std::fs::copy(&src, &dst) {
                Ok(_) => {
                    prune_exported_logs(&paths::logs_dir(), 10);
                    self.toast(format!("日志已导出：{}", dst.display()));
                }
                Err(e) => self.error = Some(format!("导出日志失败：{}", e)),
            }
        }
    }
}

fn label(ui: &mut Ui, p: &Pal, text: &str) {
    ui.label(RichText::new(text).size(TYPE_SMALL).color(p.text2));
    ui.add_space(7.0);
}

/// Dark terminal scrollbar: solid track + muted handle, independent of the
/// light/dark application theme (the terminal surface is always dark).
fn terminal_scroll_style(ui: &mut Ui) {
    let style = ui.style_mut();
    style.visuals.extreme_bg_color = TERM_SCROLL_TRACK;
    style.visuals.widgets.inactive.fg_stroke.color = TERM_SCROLL_HANDLE;
    style.visuals.widgets.inactive.bg_fill = TERM_SCROLL_HANDLE;
    style.visuals.widgets.hovered.fg_stroke.color = TERM_SCROLL_HANDLE_HOVER;
    style.visuals.widgets.hovered.bg_fill = TERM_SCROLL_HANDLE_HOVER;
    style.visuals.widgets.active.fg_stroke.color = TERM_SCROLL_HANDLE_ACTIVE;
    style.visuals.widgets.active.bg_fill = TERM_SCROLL_HANDLE_ACTIVE;
    style.visuals.widgets.inactive.rounding = Rounding::same(3.0);
    style.visuals.widgets.hovered.rounding = Rounding::same(3.0);
    style.visuals.widgets.active.rounding = Rounding::same(3.0);
    style.spacing.scroll.floating = false;
    style.spacing.scroll.foreground_color = true;
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.bar_inner_margin = 2.0;
    style.spacing.scroll.bar_outer_margin = 4.0;
}

/// One client row: last access time, client IP, visit count, denied count.
fn access_row(ui: &mut Ui, row: &crate::app::ClientAccess) {
    let ts = chrono::DateTime::from_timestamp_millis(row.last_ts)
        .map(|d| d.format("%H:%M:%S").to_string())
        .unwrap_or_else(|| row.last_ts.to_string());
    let mono = |s: String| RichText::new(s).font(FontId::new(TYPE_MONO, FontFamily::Monospace));

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), TERM_ROW),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label(mono(ts).color(TERM_TIME));
            ui.label(mono(row.ip.clone()).color(CODE_BRIGHT));
            ui.label(mono(format!("{} 次访问", row.visits)).color(TERM_DIM));
            if row.denied > 0 {
                ui.label(mono(format!("拒绝 {} 次", row.denied)).color(TERM_ERR));
            }
        },
    );
}

/// Keep only the newest `keep` GUI-exported audit copies in `dir`.
fn prune_exported_logs(dir: &std::path::Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<std::path::PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("audit-export-") && n.ends_with(".log"))
        })
        .collect();
    files.sort();
    if files.len() > keep {
        for old in &files[..files.len() - keep] {
            let _ = std::fs::remove_file(old);
        }
    }
}

/// Syntax-coloured command: `sudo`/`&&` accent, `-o …` dim, IP highlighted.
fn command_job(cmd: &str, width: f32) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let mono = |c: Color32| TextFormat {
        font_id: FontId::new(TYPE_CODE, FontFamily::Monospace),
        color: c,
        ..Default::default()
    };
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;

    let mut in_opts = false;
    for word in cmd.split_inclusive(' ') {
        let bare = word.trim_end();
        let trailing = &word[bare.len()..];
        let color = if bare == "sudo" || bare == "&&" {
            CODE_KW
        } else if bare == "-o" {
            in_opts = true;
            CODE_OPT
        } else if in_opts {
            if bare.starts_with("vers=") || bare.contains(',') {
                CODE_OPT
            } else {
                in_opts = false;
                CODE_BRIGHT
            }
        } else if let Some((ip, path)) = bare.split_once(':') {
            if ip.chars().all(|c| c.is_ascii_digit() || c == '.') && !ip.is_empty() {
                job.append(ip, 0.0, mono(CODE_IP));
                job.append(&format!(":{}", path), 0.0, mono(CODE_BRIGHT));
                if !trailing.is_empty() {
                    job.append(trailing, 0.0, mono(CODE_BRIGHT));
                }
                continue;
            }
            CODE_BRIGHT
        } else {
            CODE_BRIGHT
        };
        job.append(bare, 0.0, mono(color));
        if !trailing.is_empty() {
            job.append(trailing, 0.0, mono(color));
        }
    }
    job
}
