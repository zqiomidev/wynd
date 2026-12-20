//! Modal dialogs: About, kill confirmation, destructive confirmations and the
//! export editor.

use std::cell::Cell;

use eframe::egui::{self, RichText, Ui};
use wynd_core::exports::validate_export;
use wynd_core::ipc::{Request, Response as IpcResponse};
use wynd_core::meta;

use crate::app::{Dialog, ExportDialog, GuiApp};
use crate::theme::*;
use crate::widgets::{self, Kind};

const COMPILE_UNIX: &str = env!("COMPILE_UNIX");

/// Dependency versions resolved from Cargo.lock by the build script.
mod deps {
    include!(concat!(env!("OUT_DIR"), "/deps.rs"));
}

impl GuiApp {
    pub(crate) fn ui_dialogs(&mut self, ctx: &egui::Context, p: &Pal) {
        match self.dialog.clone() {
            Dialog::None => {}
            Dialog::About => self.dialog_about(ctx, p),
            Dialog::Kill => self.dialog_kill(ctx, p),
            Dialog::Export(dlg) => self.dialog_export(ctx, p, dlg),
            Dialog::DeleteExport { export_path } => self.dialog_delete_export(ctx, p, &export_path),
            Dialog::ClearMeta => self.dialog_clear_meta(ctx, p),
        }
    }

    fn dialog_about(&mut self, ctx: &egui::Context, p: &Pal) {
        let version = match self.config.version {
            wynd_core::types::NfsVersion::V3 => "NFSv3",
            wynd_core::types::NfsVersion::V4 => "NFSv4",
        };
        let mut close = false;
        let dim = widgets::modal(
            ctx,
            p,
            "about",
            420.0,
            |ui| {
                ui.label(
                    strong(format!("关于 {}", meta::NAME))
                        .size(TYPE_PAGE)
                        .color(p.text),
                );
                ui.add_space(12.0);

                let unix: u64 = COMPILE_UNIX.parse().unwrap_or(0);
                let build = chrono::DateTime::from_timestamp(unix as i64, 0)
                    .map(|d| {
                        d.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_else(|| "unknown".into());

                crate::app::kv_row(ui, p, "版本", meta::VERSION, false);
                crate::app::kv_row(ui, p, "构建时间", &build, false);
                crate::app::kv_row(ui, p, "协议", version, false);

                // Dependency list: names in grey, versions in mono, two per
                // row so the dialog stays compact.
                ui.add_space(10.0);
                ui.label(RichText::new("依赖").size(TYPE_SMALL).color(p.text3));
                ui.add_space(4.0);
                for pair in deps::DEPENDENCIES.chunks(2) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 20.0;
                        for (name, version) in pair {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(RichText::new(*name).size(TYPE_SMALL).color(p.text3));
                                ui.label(
                                    RichText::new(*version)
                                        .size(TYPE_SMALL)
                                        .monospace()
                                        .color(p.text2),
                                );
                            });
                        }
                    });
                }

                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if widgets::button(ui, p, "GitHub 仓库", Kind::Outline, true).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(meta::REPOSITORY));
                    }
                    if widgets::button(ui, p, "反馈 Issue", Kind::Outline, true).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(meta::ISSUES_URL));
                    }
                });
            },
            |ui| {
                widgets::dialog_actions(ui, |ui| {
                    if widgets::button_sized(ui, p, "关闭", Kind::Accent, false, 92.0, CTL_H)
                        .clicked()
                    {
                        close = true;
                    }
                });
            },
        );
        if close || dim {
            self.dialog = Dialog::None;
        }
    }

    fn dialog_kill(&mut self, ctx: &egui::Context, p: &Pal) {
        let mut cancel = false;
        let mut confirm = false;
        let dim = widgets::modal(
            ctx,
            p,
            "kill",
            430.0,
            |ui| {
                ui.label(
                    strong("退出应用并结束后台服务？")
                        .size(TYPE_PAGE)
                        .color(p.text),
                );
                ui.add_space(10.0);
                ui.label(
                    RichText::new(
                        "应用将退出，后台进程会被终止，正在使用共享目录的客户端会立即断开。",
                    )
                    .size(TYPE_BODY)
                    .color(p.text),
                );
                ui.add_space(10.0);
                for line in [
                    "未刷写的权限元数据会强制写入磁盘",
                    "托盘图标与实时日志会随应用一起关闭",
                ] {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(RichText::new("•").size(TYPE_BODY).color(p.text2));
                        ui.label(RichText::new(line).size(TYPE_BODY).color(p.text2));
                    });
                    ui.add_space(4.0);
                }
            },
            |ui| {
                widgets::dialog_actions(ui, |ui| {
                    if widgets::button_sized(ui, p, "退出并结束", Kind::Danger, false, 104.0, CTL_H)
                        .clicked()
                    {
                        confirm = true;
                    }
                    if widgets::button_sized(ui, p, "取消", Kind::Outline, false, 92.0, CTL_H)
                        .clicked()
                    {
                        cancel = true;
                    }
                });
            },
        );

        if confirm {
            self.shutdown_daemon();
        } else if cancel || dim {
            self.dialog = Dialog::None;
        }
    }

    fn dialog_delete_export(&mut self, ctx: &egui::Context, p: &Pal, path: &str) {
        let local = self
            .exports
            .iter()
            .find(|e| e.export_path == path)
            .map(|e| e.local_path.clone())
            .unwrap_or_default();
        let mut cancel = false;
        let mut confirm = false;
        let dim = widgets::modal(
            ctx,
            p,
            "delete-export",
            430.0,
            |ui| {
                ui.label(strong("删除导出？").size(TYPE_PAGE).color(p.text));
                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!("将移除导出节点 {}，客户端随后无法继续挂载。", path))
                        .size(TYPE_BODY)
                        .color(p.text),
                );
                if !local.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("本地目录 {} 不会被删除。", local))
                            .size(TYPE_SMALL)
                            .color(p.text2),
                    );
                }
            },
            |ui| {
                widgets::dialog_actions(ui, |ui| {
                    if widgets::button_sized(ui, p, "删除导出", Kind::Danger, false, 96.0, CTL_H)
                        .clicked()
                    {
                        confirm = true;
                    }
                    if widgets::button_sized(ui, p, "取消", Kind::Outline, false, 96.0, CTL_H)
                        .clicked()
                    {
                        cancel = true;
                    }
                });
            },
        );
        if confirm {
            match self.call(&Request::ExportRemove {
                export_path: path.to_string(),
            }) {
                Some(IpcResponse::Ok) => {
                    self.selected_export = None;
                    self.sync_exports();
                    self.toast("已删除导出");
                }
                Some(IpcResponse::Error { message, .. }) => self.error = Some(message),
                _ => {}
            }
            self.dialog = Dialog::None;
        } else if cancel || dim {
            self.dialog = Dialog::None;
        }
    }

    fn dialog_clear_meta(&mut self, ctx: &egui::Context, p: &Pal) {
        let count = self.meta_stats.as_ref().map(|s| s.count).unwrap_or(0);
        let mut cancel = false;
        let mut confirm = false;
        let dim = widgets::modal(
            ctx,
            p,
            "clear-meta",
            430.0,
            |ui| {
                ui.label(strong("清空权限元数据？").size(TYPE_PAGE).color(p.text));
                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!(
                        "将删除全部 {} 条 chmod 权限记录，客户端下次访问时以默认权限为准。此操作不可撤销。",
                        count
                    ))
                    .size(TYPE_BODY)
                    .color(p.text),
                );
            },
            |ui| {
                widgets::dialog_actions(ui, |ui| {
                    if widgets::button_sized(ui, p, "清空记录", Kind::Danger, false, 96.0, CTL_H)
                        .clicked()
                    {
                        confirm = true;
                    }
                    if widgets::button_sized(ui, p, "取消", Kind::Outline, false, 96.0, CTL_H)
                        .clicked()
                    {
                        cancel = true;
                    }
                });
            },
        );
        if confirm {
            match self.call(&Request::MetaClear) {
                Some(IpcResponse::Ok) => {
                    self.meta_stats = None;
                    self.refresh_meta_stats();
                    self.toast("已清空权限元数据");
                }
                Some(IpcResponse::Error { message, .. }) => self.error = Some(message),
                _ => {}
            }
            self.dialog = Dialog::None;
        } else if cancel || dim {
            self.dialog = Dialog::None;
        }
    }

    fn dialog_export(&mut self, ctx: &egui::Context, p: &Pal, mut dlg: ExportDialog) {
        let mut cancel = false;
        let mut save = false;
        let save_clicked = Cell::new(false);
        let title = if dlg.draft.index.is_some() {
            "编辑导出"
        } else {
            "新增导出"
        };
        let item = dlg.draft.to_item();
        let validation = validate_export(&item);
        let valid = validation.is_ok();
        // Only show client-side validation once the user typed something, so
        // a freshly opened blank dialog is quiet (Save starts disabled).
        let touched = !dlg.draft.local_path.trim().is_empty()
            || !dlg.draft.export_path.trim().is_empty()
            || !dlg.draft.allow.trim().is_empty();
        let inline_error: Option<String> = if let Some(e) = &dlg.error {
            Some(e.clone())
        } else if touched {
            validation.err()
        } else {
            None
        };

        let dim = widgets::modal(
            ctx,
            p,
            "export-editor",
            480.0,
            |ui| {
                ui.label(strong(title).size(TYPE_PAGE).color(p.text));
                ui.add_space(14.0);

                field(ui, p, "Windows 目录");
                let local_valid = !touched || !dlg.draft.local_path.trim().is_empty();
                widgets::text_input_ex(
                    ui,
                    p,
                    &mut dlg.draft.local_path,
                    436.0,
                    "D:\\share",
                    local_valid,
                );
                ui.add_space(12.0);

                field(ui, p, "导出节点");
                let exp = dlg.draft.export_path.trim();
                let export_valid =
                    !touched || (exp.starts_with('/') && !exp.contains(char::is_whitespace));
                widgets::text_input_ex(
                    ui,
                    p,
                    &mut dlg.draft.export_path,
                    436.0,
                    "/share",
                    export_valid,
                );
                ui.add_space(12.0);

                field(ui, p, "客户端白名单（可选）");
                widgets::text_input(
                    ui,
                    p,
                    &mut dlg.draft.allow,
                    436.0,
                    "留空 = 所有客户端；多个用逗号分隔，如 192.168.1.0/24, 10.0.0.5",
                );
                ui.add_space(14.0);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    widgets::toggle(ui, p, &mut dlg.draft.read_write);
                    ui.label(
                        RichText::new(if dlg.draft.read_write {
                            "读写"
                        } else {
                            "只读"
                        })
                        .size(TYPE_BODY)
                        .color(p.text),
                    );
                });

                // Reserve a fixed validation line so the centered dialog does
                // not jump vertically when an error appears/disappears.
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(
                    egui::Vec2::new(ui.available_width(), 20.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        if let Some(err) = &inline_error {
                            ui.label(RichText::new(err).size(TYPE_SMALL).color(p.danger));
                        }
                    },
                );
            },
            |ui| {
                widgets::dialog_actions(ui, |ui| {
                    let save_btn = widgets::button_sized_enabled(
                        ui,
                        p,
                        "保存",
                        Kind::Accent,
                        valid,
                        false,
                        96.0,
                        CTL_H,
                    );
                    if valid && save_btn.clicked() {
                        save_clicked.set(true);
                    }
                    if widgets::button_sized(ui, p, "取消", Kind::Outline, false, 96.0, CTL_H)
                        .clicked()
                    {
                        cancel = true;
                    }
                });
            },
        );
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        // If focus is on 取消, Enter activates that button; don't let the
        // global Enter shortcut save on top of the cancellation.
        if valid && (save_clicked.get() || (enter && !cancel)) {
            save = true;
        }

        if save {
            let item = dlg.draft.to_item();
            let resp = if let Some(old) = dlg.draft.original_export_path.clone() {
                self.call(&Request::ExportUpdate {
                    old_export_path: old,
                    item,
                })
            } else {
                self.call(&Request::ExportAdd { item })
            };
            match resp {
                Some(IpcResponse::Ok) => {
                    self.dialog = Dialog::None;
                    self.sync_exports();
                    self.toast(if title == "编辑导出" {
                        "导出已更新"
                    } else {
                        "导出已新增"
                    });
                }
                Some(IpcResponse::Error { message, .. }) => {
                    self.dialog = Dialog::Export(ExportDialog {
                        draft: dlg.draft,
                        error: Some(message),
                    });
                }
                _ => {
                    let msg = self
                        .error
                        .clone()
                        .unwrap_or_else(|| "无法连接后台服务，请稍后重试".into());
                    self.dialog = Dialog::Export(ExportDialog {
                        draft: dlg.draft,
                        error: Some(msg),
                    });
                }
            }
        } else if cancel || dim {
            self.dialog = Dialog::None;
        } else {
            self.dialog = Dialog::Export(ExportDialog {
                draft: dlg.draft,
                error: if touched { dlg.error } else { None },
            });
        }
    }
}

fn field(ui: &mut Ui, p: &Pal, text: &str) {
    ui.label(RichText::new(text).size(TYPE_SMALL).color(p.text2));
    ui.add_space(6.0);
}
