//! Page 2 · 配置 — exports table plus grouped settings cards. Every control
//! writes through immediately (text fields commit on blur/Enter); there is no
//! save button.

use eframe::egui::{self, Align, Layout, Margin, Pos2, Rect, RichText, Sense, Ui, Vec2};
use wynd_core::config::{LogRotate, StorageStrategy, Theme};
use wynd_core::types::NfsVersion;

use crate::app::{Dialog, ExportDialog, ExportDraft, GuiApp};
use crate::theme::*;
use crate::widgets::{self, Kind};

/// Table layout: the four data columns share the width left of a fixed-width
/// actions column. A *proportional* actions column used to eat ~19% of the
/// card (~186px) for two ~50px text buttons, leaving a wide dead zone between
/// the allowlist and 编辑/删除 on large windows. Weights sum to 1.
const COLS: [f32; 4] = [0.53, 0.14, 0.08, 0.25];
const ACTIONS_W: f32 = 124.0;

fn data_w(w: f32) -> f32 {
    (w - ACTIONS_W).max(1.0)
}

fn col_x(w: f32, i: usize) -> f32 {
    COLS.iter().take(i).sum::<f32>() * data_w(w)
}

fn col_w(w: f32, i: usize) -> f32 {
    COLS[i] * data_w(w)
}

impl GuiApp {
    pub(crate) fn page_config(&mut self, ui: &mut Ui, p: &Pal) {
        // Metadata usage is a one-shot read, not a poll.
        if !self.meta_loaded {
            self.meta_loaded = true;
            self.refresh_meta_stats();
        }

        ui.horizontal(|ui| {
            ui.label(strong("配置").size(TYPE_PAGE).color(p.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let saved = self
                    .saved_until
                    .is_some_and(|t| t > std::time::Instant::now());
                if saved {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(120));
                    ui.label(RichText::new("已自动保存").size(TYPE_SMALL).color(p.text3));
                    crate::icons::icon(ui, crate::icons::Icon::Check, 15.0, p.ok, 2.4);
                }
            });
        });
        ui.add_space(16.0);

        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if let Ok(v) = std::env::var("WYND_GUI_SCROLL") {
            if let Ok(off) = v.parse::<f32>() {
                scroll = scroll.vertical_scroll_offset(off);
            }
        }
        // The parent content box is already capped at CONTENT_W and centred;
        // keep this in sync so a narrow window does not double-shrink scroll.
        let content_w = ui.available_width().min(CONTENT_W);
        scroll.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_max_width(content_w);
            self.sec_exports(ui, p);
            ui.add_space(24.0);
            self.sec_service(ui, p);
            ui.add_space(24.0);
            self.sec_mount(ui, p);
            ui.add_space(24.0);
            self.sec_metadata(ui, p);
            ui.add_space(24.0);
            self.sec_appearance(ui, p);
            ui.add_space(24.0);
        });
    }

    // -- 共享与权限 ---------------------------------------------------------

    fn sec_exports(&mut self, ui: &mut Ui, p: &Pal) {
        let mut reload = false;
        let mut add = false;
        let mut edit: Option<usize> = None;
        let mut remove: Option<String> = None;
        section_head(ui, p, "共享与权限", |ui| {
            // Actions lay out right-to-left, so the first one added ends up
            // rightmost: 新增导出 sits at the far right.
            if widgets::button(ui, p, "新增导出", Kind::Accent, true).clicked() {
                add = true;
            }
            if widgets::button(ui, p, "重载导出", Kind::Outline, true).clicked() {
                reload = true;
            }
        });

        widgets::card(p).show(ui, |ui| {
            if self.exports.is_empty() {
                egui::Frame::none()
                    .inner_margin(Margin::symmetric(16.0, 20.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(
                                "还没有导出项。点右上角「新增导出」添加一个 Windows 目录。",
                            )
                            .size(TYPE_BODY)
                            .color(p.text3),
                        );
                    });
            } else {
                self.export_table(ui, p, &mut edit, &mut remove);
            }

            // 默认访问策略 lives with the exports: it is the fallback policy.
            widgets::hairline(ui, p);
            let mut allow_all = self.config.default_allow_all;
            widgets::row(
                ui,
                p,
                "默认访问策略",
                Some("关闭后仅白名单客户端可挂载"),
                true,
                190.0,
                |ui| {
                    widgets::combo(
                        ui,
                        p,
                        "allow_all",
                        190.0,
                        if allow_all {
                            "全部允许"
                        } else {
                            "仅白名单"
                        },
                        |ui| {
                            ui.selectable_value(&mut allow_all, true, "全部允许");
                            ui.selectable_value(&mut allow_all, false, "仅白名单");
                        },
                    );
                },
            );
            if allow_all != self.config.default_allow_all {
                self.config.default_allow_all = allow_all;
                self.save_config();
            }
        });

        if reload {
            self.reload_exports_from_disk();
        }
        if add {
            self.dialog = Dialog::Export(ExportDialog {
                draft: ExportDraft::blank(),
                error: None,
            });
        }
        if let Some(i) = edit {
            if let Some(ex) = self.exports.get(i) {
                self.dialog = Dialog::Export(ExportDialog {
                    draft: ExportDraft::from_item(ex, i),
                    error: None,
                });
            }
        }
        if let Some(path) = remove {
            self.dialog = Dialog::DeleteExport { export_path: path };
        }
    }

    fn export_table(
        &self,
        ui: &mut Ui,
        p: &Pal,
        edit: &mut Option<usize>,
        remove: &mut Option<String>,
    ) {
        let w = ui.max_rect().width();

        // Header: 13px captions with hairline underneath.
        let (hdr, _) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::hover());
        for (i, t) in ["Windows 目录", "导出节点", "权限", "客户端白名单"]
            .iter()
            .enumerate()
        {
            cell(ui, hdr, col_x(w, i) + 16.0, col_w(w, i) - 32.0, |ui| {
                ui.label(RichText::new(*t).size(TYPE_SMALL).color(p.text3));
            });
        }
        cell(ui, hdr, w - ACTIONS_W, ACTIONS_W - 12.0, |ui| {
            // Painted at the exact centre of the actions column so the header
            // lines up with the button group below it.
            let rect = ui.max_rect();
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "操作",
                egui::FontId::new(TYPE_SMALL, egui::FontFamily::Proportional),
                p.text3,
            );
        });
        widgets::hairline(ui, p);

        let n = self.exports.len();
        for (i, ex) in self.exports.iter().enumerate() {
            let (row, resp) = ui.allocate_exact_size(Vec2::new(w, 40.0), Sense::hover());
            if resp.hovered() {
                ui.painter()
                    .rect_filled(row, egui::Rounding::ZERO, p.card_hover);
            }

            cell(ui, row, col_x(w, 0) + 16.0, col_w(w, 0) - 32.0, |ui| {
                // Fit the path to the column in pixels: a fixed character
                // budget either wasted the cell or still overflowed it.
                // Middle elision keeps the drive and the leaf folder visible.
                let shown = widgets::elide_middle_px(
                    ui,
                    &ex.local_path,
                    ui.max_rect().width() - 2.0,
                    TYPE_MONO,
                    true,
                );
                ui.label(mono_text(&shown, p.text))
                    .on_hover_text(&ex.local_path);
            });
            cell(ui, row, col_x(w, 1) + 16.0, col_w(w, 1) - 32.0, |ui| {
                let shown = widgets::elide_end_px(
                    ui,
                    &ex.export_path,
                    ui.max_rect().width() - 2.0,
                    TYPE_MONO,
                    true,
                );
                ui.label(mono_text(&shown, p.text))
                    .on_hover_text(&ex.export_path);
            });
            cell(ui, row, col_x(w, 2) + 16.0, col_w(w, 2) - 32.0, |ui| {
                ui.label(
                    RichText::new(if ex.read_write { "读写" } else { "只读" })
                        .size(TYPE_CTL)
                        .color(p.text),
                );
            });
            cell(ui, row, col_x(w, 3) + 16.0, col_w(w, 3) - 32.0, |ui| {
                let allow = if ex.allow_cidrs.is_empty() {
                    "所有客户端".to_string()
                } else {
                    ex.allow_cidrs.join(", ")
                };
                let shown = if ex.allow_cidrs.is_empty() {
                    widgets::elide_end_px(ui, &allow, ui.max_rect().width() - 2.0, TYPE_CTL, false)
                } else {
                    widgets::elide_end_px(ui, &allow, ui.max_rect().width() - 2.0, TYPE_MONO, true)
                };
                if ex.allow_cidrs.is_empty() {
                    ui.label(RichText::new(shown).size(TYPE_CTL).color(p.text));
                } else {
                    ui.label(mono_text(&shown, p.text));
                }
            });
            cell(ui, row, w - ACTIONS_W, ACTIONS_W - 12.0, |ui| {
                // The group is centred in the column (like the header) and
                // keeps the 编辑 → 删除 reading order.
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if widgets::button(ui, p, "编辑", Kind::Ghost, true).clicked() {
                        *edit = Some(i);
                    }
                    if widgets::button(ui, p, "删除", Kind::GhostDanger, true).clicked() {
                        *remove = Some(ex.export_path.clone());
                    }
                });
            });

            if i + 1 < n {
                widgets::hairline(ui, p);
            }
        }
    }

    // -- 服务 ---------------------------------------------------------------

    fn sec_service(&mut self, ui: &mut Ui, p: &Pal) {
        section_head(ui, p, "服务", |_ui| {});
        widgets::card(p).show(ui, |ui| {
            // NFS 监听端口 — committed on blur/Enter (never per keystroke, so
            // typing a new port doesn't briefly restart the backend with "2").
            let parsed_listen = self
                .listen_port_buf
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|v| *v > 0);
            let listen_same = parsed_listen == Some(self.config.ipc_port);
            let listen_valid = parsed_listen.is_some() && !listen_same;
            let listen_desc = if parsed_listen.is_none() {
                "端口必须是 1–65535 的整数"
            } else if listen_same {
                "不能与 IPC 端口相同"
            } else {
                "客户端连接的 TCP 端口"
            };
            let mut buf = self.listen_port_buf.clone();
            let mut input_resp: Option<egui::Response> = None;
            widgets::row_colored(
                ui,
                p,
                "NFS 监听端口",
                Some(listen_desc),
                if listen_valid { p.text3 } else { p.danger },
                false,
                130.0,
                |ui| {
                    input_resp = Some(widgets::text_input_ex(
                        ui,
                        p,
                        &mut buf,
                        130.0,
                        "2049",
                        listen_valid,
                    ));
                },
            );
            let committed = input_resp.map(|r| r.lost_focus()).unwrap_or(false);
            if committed {
                if listen_valid {
                    let v = parsed_listen.unwrap_or(self.config.listen_port);
                    if v != self.config.listen_port {
                        self.config.listen_port = v;
                        self.listen_port_buf = v.to_string();
                        self.save_config();
                        self.toast("已更新 NFS 监听端口");
                    } else {
                        self.listen_port_buf = buf.trim().to_string();
                    }
                } else {
                    self.listen_port_buf = self.config.listen_port.to_string();
                }
            } else {
                self.listen_port_buf = buf;
            }

            // IPC 端口
            let parsed_ipc = self
                .ipc_port_buf
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|v| *v > 0);
            let ipc_same = parsed_ipc == Some(self.config.listen_port);
            let ipc_valid = parsed_ipc.is_some() && !ipc_same;
            let ipc_desc = if parsed_ipc.is_none() {
                "端口必须是 1–65535 的整数"
            } else if ipc_same {
                "不能与 NFS 监听端口相同"
            } else {
                "GUI / CLI 与后台服务通信，改动后需重启后台服务生效"
            };
            let mut buf = self.ipc_port_buf.clone();
            let mut input_resp: Option<egui::Response> = None;
            widgets::row_colored(
                ui,
                p,
                "IPC 端口",
                Some(ipc_desc),
                if ipc_valid { p.text3 } else { p.danger },
                false,
                130.0,
                |ui| {
                    input_resp = Some(widgets::text_input_ex(
                        ui, p, &mut buf, 130.0, "19421", ipc_valid,
                    ));
                },
            );
            let committed = input_resp.map(|r| r.lost_focus()).unwrap_or(false);
            if committed {
                if ipc_valid {
                    let v = parsed_ipc.unwrap_or(self.config.ipc_port);
                    if v != self.config.ipc_port {
                        self.config.ipc_port = v;
                        self.ipc_port_buf = v.to_string();
                        self.save_config();
                        self.toast("IPC 端口已保存，重启后台服务后生效");
                    } else {
                        self.ipc_port_buf = buf.trim().to_string();
                    }
                } else {
                    self.ipc_port_buf = self.config.ipc_port.to_string();
                }
            } else {
                self.ipc_port_buf = buf;
            }

            // 协议版本
            let mut ver = self.config.version;
            widgets::row(
                ui,
                p,
                "协议版本",
                Some("NFSv4 尚未实现"),
                false,
                130.0,
                |ui| {
                    widgets::combo(ui, p, "ver", 130.0, ver_label(ver), |ui| {
                        for v in NfsVersion::all() {
                            if *v == NfsVersion::V3 {
                                ui.selectable_value(&mut ver, *v, ver_label(*v));
                            } else {
                                ui.add_enabled(
                                    false,
                                    egui::Button::new(
                                        RichText::new(format!("{}（未实现）", ver_label(*v)))
                                            .size(TYPE_CTL),
                                    ),
                                );
                            }
                        }
                    });
                },
            );
            if ver != self.config.version {
                self.config.version = ver;
                self.save_config();
            }

            // 开机自启
            let mut autostart = self.config.daemon_autostart;
            widgets::row(
                ui,
                p,
                "开机自启",
                Some("随系统启动后台服务并自动启动 NFS，不打开本窗口"),
                false,
                40.0,
                |ui| {
                    widgets::toggle(ui, p, &mut autostart);
                },
            );
            if autostart != self.config.daemon_autostart {
                self.set_daemon_autostart(autostart);
            }

            // 关闭窗口时最小化到托盘
            let mut minimize = self.config.close_to_tray;
            widgets::row(
                ui,
                p,
                "关闭窗口时最小化到托盘",
                Some("关闭按钮隐藏到系统托盘，后台服务继续运行；左下角电源按钮才会退出并结束后台"),
                false,
                40.0,
                |ui| {
                    widgets::toggle(ui, p, &mut minimize);
                },
            );
            if minimize != self.config.close_to_tray {
                self.config.close_to_tray = minimize;
                self.save_config();
            }

            // 退出应用并结束后台服务
            let mut kill = false;
            widgets::row(
                ui,
                p,
                "退出应用并结束后台服务",
                Some("关闭应用窗口并终止后台进程，断开所有客户端连接"),
                true,
                120.0,
                |ui| {
                    if widgets::button(ui, p, "退出并结束", Kind::Danger, false).clicked() {
                        kill = true;
                    }
                },
            );
            if kill {
                self.dialog = Dialog::Kill;
            }
        });
    }

    // -- 挂载命令 -----------------------------------------------------------

    fn sec_mount(&mut self, ui: &mut Ui, p: &Pal) {
        section_head(ui, p, "挂载命令", |_ui| {});
        widgets::card(p).show(ui, |ui| {
            let point_buf = self.mount_point_buf.trim().to_string();
            let point_valid = wynd_core::mount::validate_mount_args(&point_buf, "").is_ok();
            let point_desc = if point_valid {
                "生成命令时使用的客户端挂载点"
            } else {
                "挂载目录必须以 / 开头，仅允许字母、数字与 / _ . -，例如 /mnt/nfs"
            };
            let mut point = self.mount_point_buf.clone();
            let mut resp1: Option<egui::Response> = None;
            widgets::row_colored(
                ui,
                p,
                "默认挂载目录",
                Some(point_desc),
                if point_valid { p.text3 } else { p.danger },
                false,
                260.0,
                |ui| {
                    resp1 = Some(widgets::text_input_ex(
                        ui,
                        p,
                        &mut point,
                        260.0,
                        "/mnt/nfs",
                        point_valid,
                    ));
                },
            );
            if resp1.map(|r| r.lost_focus()).unwrap_or(false) {
                if point_valid {
                    if point.trim() != self.config.mount_point {
                        self.config.mount_point = point.trim().to_string();
                        self.mount_point_buf = point.trim().to_string();
                        self.save_config();
                    } else {
                        self.mount_point_buf = point.trim().to_string();
                    }
                } else {
                    self.mount_point_buf = self.config.mount_point.clone();
                }
            } else {
                self.mount_point_buf = point;
            }

            let mut opts = self.mount_options_buf.clone();
            let mut resp2: Option<egui::Response> = None;
            widgets::row(
                ui,
                p,
                "高级挂载参数",
                Some("追加到 mount -o 的参数，留空则不带 -o"),
                true,
                260.0,
                |ui| {
                    resp2 = Some(widgets::text_input(
                        ui,
                        p,
                        &mut opts,
                        260.0,
                        "vers=3,nolock,proto=tcp",
                    ));
                },
            );
            if resp2.map(|r| r.lost_focus()).unwrap_or(false) {
                if opts.trim() != self.config.mount_options {
                    self.config.mount_options = opts.trim().to_string();
                    self.mount_options_buf = opts.trim().to_string();
                    self.save_config();
                } else {
                    self.mount_options_buf = opts.trim().to_string();
                }
            } else {
                self.mount_options_buf = opts;
            }
        });
    }

    // -- 权限元数据 ---------------------------------------------------------

    fn sec_metadata(&mut self, ui: &mut Ui, p: &Pal) {
        section_head(ui, p, "权限元数据", |_ui| {});
        widgets::card(p).show(ui, |ui| {
            let mut strategy = self.config.storage_strategy;
            widgets::row(
                ui,
                p,
                "存储策略",
                Some("NFS 协议层 chmod 视图，不等同于 Windows ACL；切换后重启后台服务生效"),
                false,
                190.0,
                |ui| {
                    let label = match strategy {
                        StorageStrategy::Sled => "Sled KV（推荐）",
                        StorageStrategy::DebouncedJson => "延迟批量刷写",
                    };
                    widgets::combo(ui, p, "strategy", 190.0, label, |ui| {
                        ui.selectable_value(
                            &mut strategy,
                            StorageStrategy::Sled,
                            "Sled KV（推荐）",
                        );
                        ui.selectable_value(
                            &mut strategy,
                            StorageStrategy::DebouncedJson,
                            "延迟批量刷写",
                        );
                    });
                },
            );
            if strategy != self.config.storage_strategy {
                self.config.storage_strategy = strategy;
                self.save_config();
                self.toast("存储策略已保存，重启后台服务后生效");
            }

            let mut load = self.config.load_meta_on_start;
            widgets::row(
                ui,
                p,
                "启动时恢复权限视图",
                None,
                false,
                40.0,
                |ui| {
                    widgets::toggle(ui, p, &mut load);
                },
            );
            if load != self.config.load_meta_on_start {
                self.config.load_meta_on_start = load;
                self.save_config();
            }

            let stats = self
                .meta_stats
                .as_ref()
                .map(|s| {
                    if s.count == 0 {
                        "0 条记录".to_string()
                    } else {
                        format!(
                            "{} 条记录 · {}",
                            widgets::thousands(s.count as u64),
                            widgets::human_bytes(s.db_size_bytes)
                        )
                    }
                })
                .unwrap_or_else(|| "—".to_string());
            let mut clear = false;
            widgets::row(ui, p, "元数据占用", Some(&stats), true, 100.0, |ui| {
                if widgets::button(ui, p, "清空记录", Kind::Outline, false).clicked() {
                    clear = true;
                }
            });
            if clear {
                self.dialog = Dialog::ClearMeta;
            }
        });
    }

    // -- 外观与日志 ---------------------------------------------------------

    fn sec_appearance(&mut self, ui: &mut Ui, p: &Pal) {
        section_head(ui, p, "外观与日志", |_ui| {});
        widgets::card(p).show(ui, |ui| {
            let mut theme = self.config.theme;
            widgets::row(ui, p, "主题", None, false, 130.0, |ui| {
                widgets::combo(ui, p, "theme", 130.0, theme_label(theme), |ui| {
                    ui.selectable_value(&mut theme, Theme::System, "跟随系统");
                    ui.selectable_value(&mut theme, Theme::Light, "浅色");
                    ui.selectable_value(&mut theme, Theme::Dark, "深色");
                });
            });
            if theme != self.config.theme {
                self.config.theme = theme;
                self.save_config();
            }

            let mut level = self.config.log_level.clone();
            let level_desc = match level.as_str() {
                "warn" => "只记录被拒绝的访问与 chmod 事件",
                "error" => "只记录被拒绝的访问事件",
                _ => "记录全部访问事件",
            };
            widgets::row(ui, p, "日志级别", Some(level_desc), false, 130.0, |ui| {
                widgets::combo(ui, p, "loglevel", 130.0, level_label(&level), |ui| {
                    for lv in ["info", "warn", "error"] {
                        ui.selectable_value(&mut level, lv.to_string(), level_label(lv));
                    }
                });
            });
            if level != self.config.log_level {
                self.config.log_level = level;
                self.save_config();
            }

            let mut rotate = self.config.log_rotate;
            widgets::row(
                ui,
                p,
                "日志轮转",
                Some("写入 data\\logs\\audit.log 时生效"),
                false,
                170.0,
                |ui| {
                    widgets::combo(ui, p, "rotate", 170.0, rotate_label(rotate), |ui| {
                        ui.selectable_value(&mut rotate, LogRotate::Size, "按大小 10 MB");
                        ui.selectable_value(&mut rotate, LogRotate::Daily, "按天");
                        ui.selectable_value(&mut rotate, LogRotate::Never, "不轮转");
                    });
                },
            );
            if rotate != self.config.log_rotate {
                self.config.log_rotate = rotate;
                self.save_config();
            }

            let mut keep = self.config.log_keep_files;
            let keep_label = format!("保留 {keep} 份");
            widgets::row(
                ui,
                p,
                "历史日志",
                Some("audit.log.1、.2… 按份切片，超出自动清理"),
                true,
                140.0,
                |ui| {
                    widgets::combo(ui, p, "logkeep", 140.0, &keep_label, |ui| {
                        for n in [3usize, 5, 7, 14] {
                            ui.selectable_value(&mut keep, n, format!("保留 {n} 份"));
                        }
                    });
                },
            );
            if keep != self.config.log_keep_files {
                self.config.log_keep_files = keep;
                self.save_config();
            }
        });
    }
}

// -- helpers ----------------------------------------------------------------

fn section_head(ui: &mut Ui, p: &Pal, title: &str, actions: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.label(strong(title).size(TYPE_BODY).color(p.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            actions(ui);
        });
    });
    ui.add_space(10.0);
}

/// Table cell pinned to absolute x/width so header and body cannot drift.
fn cell(ui: &mut Ui, row: Rect, x: f32, w: f32, add: impl FnOnce(&mut Ui)) {
    let rect = Rect::from_min_size(
        Pos2::new(row.left() + x, row.top()),
        Vec2::new(w, row.height()),
    );
    // Keep the parent's clip rect (the scroll viewport) in the intersection:
    // clipping to the cell alone let rows paint over the page title while
    // scrolling, which looked like stale content left behind.
    let clip = ui.clip_rect().intersect(rect);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.set_clip_rect(clip);
    add(&mut child);
}

fn mono_text(s: &str, color: egui::Color32) -> RichText {
    RichText::new(s).size(TYPE_MONO).monospace().color(color)
}

fn ver_label(v: NfsVersion) -> &'static str {
    match v {
        NfsVersion::V3 => "NFSv3",
        NfsVersion::V4 => "NFSv4",
    }
}

fn theme_label(t: Theme) -> &'static str {
    match t {
        Theme::System => "跟随系统",
        Theme::Light => "浅色",
        Theme::Dark => "深色",
    }
}

fn level_label(l: &str) -> &'static str {
    match l {
        "warn" => "警告",
        "error" => "错误",
        _ => "信息",
    }
}

fn rotate_label(r: LogRotate) -> &'static str {
    match r {
        LogRotate::Size => "按大小 10 MB",
        LogRotate::Daily => "按天",
        LogRotate::Never => "不轮转",
    }
}
