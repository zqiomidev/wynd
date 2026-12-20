//! Window chrome: custom title bar (the mockup puts 关于 next to the caption
//! buttons), the navigation rail, and resize hit-testing for an undecorated
//! window.

use eframe::egui::{
    self, Color32, FontFamily, FontId, Pos2, Rect, Rounding, Sense, Stroke, Ui, Vec2,
};

use crate::app::{Dialog, GuiApp, Page};
use crate::icons::{self, Icon};
use crate::theme::*;
use crate::widgets;

/// Caption buttons are 46px wide, the About button 36px — Windows metrics.
const CAP_W: f32 = 46.0;
const ABOUT_W: f32 = 36.0;

pub fn title_bar(app: &mut GuiApp, ctx: &egui::Context, p: &Pal) {
    egui::TopBottomPanel::top("titlebar")
        .exact_height(TITLEBAR_H)
        .resizable(false)
        .frame(egui::Frame::none().fill(p.bg))
        .show(ctx, |ui| {
            let bar = ui.max_rect();
            ui.painter().rect_filled(
                Rect::from_min_max(
                    Pos2::new(bar.left(), bar.bottom() - 1.0),
                    bar.right_bottom(),
                ),
                Rounding::ZERO,
                p.line,
            );

            let right_cluster = ABOUT_W + CAP_W * 3.0;
            let drag_rect = Rect::from_min_max(
                bar.left_top(),
                Pos2::new(bar.right() - right_cluster, bar.bottom()),
            );

            // Drag region first so the buttons painted below win hit-testing.
            let drag = ui.interact(
                drag_rect,
                egui::Id::new("titlebar_drag"),
                Sense::click_and_drag(),
            );
            if drag.drag_started() || (drag.dragged() && ctx.input(|i| i.pointer.any_down())) {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if drag.double_clicked() {
                let maxed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maxed));
            }

            // App icon + title: the new raster app mark is the only logo in
            // the chrome (the rail no longer repeats it).
            let icon_rect = Rect::from_center_size(
                Pos2::new(bar.left() + 16.0, bar.center().y),
                Vec2::splat(22.0),
            );
            let tex = app_icon_texture(ui.ctx());
            ui.painter().image(
                tex.id(),
                icon_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            ui.painter().text(
                Pos2::new(icon_rect.right() + 6.0, bar.center().y),
                egui::Align2::LEFT_CENTER,
                wynd_core::meta::NAME,
                FontId::new(TYPE_SMALL + 0.5, FontFamily::Proportional),
                p.text2,
            );

            // About — sits exactly where Windows puts the caption buttons.
            let about_rect = Rect::from_min_size(
                Pos2::new(bar.right() - right_cluster, bar.top()),
                Vec2::new(ABOUT_W, TITLEBAR_H),
            );
            let about = ui.interact(about_rect, egui::Id::new("tb_about"), Sense::click());
            if about.hovered() {
                ui.painter()
                    .rect_filled(about_rect, Rounding::ZERO, p.wash());
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            ui.painter().rect_filled(
                Rect::from_min_max(
                    Pos2::new(about_rect.right() - 1.0, bar.top()),
                    about_rect.right_bottom(),
                ),
                Rounding::ZERO,
                p.line,
            );
            icons::icon_at(
                ui,
                Icon::About,
                Rect::from_center_size(about_rect.center(), Vec2::splat(16.0)),
                if about.hovered() { p.text } else { p.text2 },
                1.7,
            );
            if about.clicked() {
                app.dialog = Dialog::About;
            }

            caption(ui, p, bar, 0, Cap::Minimize, app, ctx);
            caption(ui, p, bar, 1, Cap::Maximize, app, ctx);
            caption(ui, p, bar, 2, Cap::Close, app, ctx);
        });
}

#[derive(Clone, Copy, PartialEq)]
enum Cap {
    Minimize,
    Maximize,
    Close,
}

fn caption(
    ui: &mut Ui,
    p: &Pal,
    bar: Rect,
    idx: usize,
    kind: Cap,
    _app: &mut GuiApp,
    ctx: &egui::Context,
) {
    let right = bar.right() - CAP_W * (2 - idx) as f32;
    let rect = Rect::from_min_size(
        Pos2::new(right - CAP_W, bar.top()),
        Vec2::new(CAP_W, TITLEBAR_H),
    );
    let resp = ui.interact(rect, egui::Id::new(("tb_cap", idx)), Sense::click());
    let hovered = resp.hovered();

    if hovered {
        let fill = if kind == Cap::Close {
            p.danger
        } else {
            p.wash()
        };
        ui.painter().rect_filled(rect, Rounding::ZERO, fill);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let fg = if hovered && kind == Cap::Close {
        Color32::WHITE
    } else {
        p.text
    };
    let c = rect.center();
    let st = Stroke::new(1.0_f32, fg);
    match kind {
        Cap::Minimize => {
            ui.painter()
                .line_segment([Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x + 5.0, c.y)], st);
        }
        Cap::Maximize => {
            let maxed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            if maxed {
                // Restore: two offset squares.
                for off in [Vec2::new(-1.0, 1.0), Vec2::new(1.0, -1.0)] {
                    ui.painter().rect_stroke(
                        Rect::from_min_size(
                            Pos2::new(c.x - 4.5 + off.x, c.y - 4.5 + off.y),
                            Vec2::splat(8.0),
                        ),
                        Rounding::ZERO,
                        st,
                    );
                }
            } else {
                ui.painter().rect_stroke(
                    Rect::from_center_size(c, Vec2::splat(9.0)),
                    Rounding::ZERO,
                    st,
                );
            }
        }
        Cap::Close => {
            ui.painter().line_segment(
                [
                    Pos2::new(c.x - 4.5, c.y - 4.5),
                    Pos2::new(c.x + 4.5, c.y + 4.5),
                ],
                st,
            );
            ui.painter().line_segment(
                [
                    Pos2::new(c.x + 4.5, c.y - 4.5),
                    Pos2::new(c.x - 4.5, c.y + 4.5),
                ],
                st,
            );
        }
    }

    if resp.clicked() {
        match kind {
            Cap::Minimize => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
            Cap::Maximize => {
                let maxed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maxed));
            }
            Cap::Close => {
                // Default: hide to the system tray; the app, tray icon and
                // separate daemon (NFS service) keep running.
                if _app.config.close_to_tray {
                    _app.hide_to_tray(ctx);
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
}

// -- rail -------------------------------------------------------------------

pub fn rail(app: &mut GuiApp, ui: &mut Ui, p: &Pal) {
    let r = ui.max_rect();
    ui.painter().rect_filled(r, Rounding::ZERO, p.bg);
    ui.painter().rect_filled(
        Rect::from_min_max(Pos2::new(r.right() - 1.0, r.top()), r.right_bottom()),
        Rounding::ZERO,
        p.line,
    );

    ui.add_space(10.0);
    // Navigation lives at the top-left under the single app icon in the
    // title bar: 操作 then 配置.
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        if widgets::nav_button(ui, p, Icon::Run, app.page == Page::Run)
            .on_hover_text("操作")
            .clicked()
        {
            app.page = Page::Run;
        }
        if widgets::nav_button(ui, p, Icon::Config, app.page == Page::Config)
            .on_hover_text("配置")
            .clicked()
        {
            app.page = Page::Config;
        }
    });

    ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
        ui.add_space(10.0);

        // Bottom-left power: exit the GUI *and* stop the background daemon
        // (with confirmation).
        if widgets::rail_icon_button(ui, p, Icon::Power, p.danger)
            .on_hover_text("退出应用并结束后台服务")
            .clicked()
        {
            app.dialog = Dialog::Kill;
        }
        ui.add_space(8.0);

        let running = app.running();
        if widgets::svc_button(ui, p, running)
            .on_hover_text(if running {
                "停止服务"
            } else {
                "启动服务"
            })
            .clicked()
        {
            app.toggle_service();
        }
    });
}

/// Load the 256px app mark once per context for the title bar.
fn app_icon_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::new("wynd_app_icon");
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return t;
    }
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [256, 256],
        include_bytes!("../assets/app_icon.rgba"),
    );
    let tex = ctx.load_texture("wynd_app_icon", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}

// -- undecorated window resize ---------------------------------------------

pub fn resize_handles(ctx: &egui::Context) {
    // Hit-test edges directly from pointer input instead of placing a
    // full-screen foreground Area: an Area above the panels would swallow
    // every click meant for the rail / pages (egui hit-tests topmost layer).
    use egui::viewport::ResizeDirection as D;
    let r = ctx.screen_rect();
    const M: f32 = 5.0;
    let pos = ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.latest_pos()));
    let Some(pos) = pos else {
        return;
    };
    let left = pos.x <= r.left() + M;
    let right = pos.x >= r.right() - M;
    let top = pos.y <= r.top() + M;
    let bottom = pos.y >= r.bottom() - M;
    let hit: Option<(D, egui::CursorIcon)> = match (left, right, top, bottom) {
        (true, _, true, _) => Some((D::NorthWest, egui::CursorIcon::ResizeNwSe)),
        (_, true, true, _) => Some((D::NorthEast, egui::CursorIcon::ResizeNeSw)),
        (true, _, _, true) => Some((D::SouthWest, egui::CursorIcon::ResizeNwSe)),
        (_, true, _, true) => Some((D::SouthEast, egui::CursorIcon::ResizeNeSw)),
        (true, _, _, _) => Some((D::West, egui::CursorIcon::ResizeHorizontal)),
        (_, true, _, _) => Some((D::East, egui::CursorIcon::ResizeHorizontal)),
        (_, _, true, _) => Some((D::North, egui::CursorIcon::ResizeVertical)),
        (_, _, _, true) => Some((D::South, egui::CursorIcon::ResizeVertical)),
        _ => None,
    };
    if let Some((dir, cursor)) = hit {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }
}
