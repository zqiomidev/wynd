//! Shared control vocabulary: cards, rows, buttons, inputs, modal shell.
//!
//! Everything here is measured to the mockup's CSS, so pages only describe
//! structure, never ad-hoc sizes.

use eframe::egui::{
    self, Align, Align2, Color32, FontFamily, FontId, Layout, Margin, Pos2, Rect, Response,
    RichText, Rounding, Sense, Stroke, Ui, Vec2,
};

use super::icons::{self, Icon};
use super::theme::*;

// -- cards ------------------------------------------------------------------

/// Card shell: 8px rounding, 1px hairline, no inner margin (rows carry their
/// own 16px padding so their separators can run edge to edge).
pub fn card(p: &Pal) -> egui::Frame {
    egui::Frame::none()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.line))
        .rounding(Rounding::same(R_CARD))
}

/// Card title bar: 9/14 padding, 1px bottom hairline, optional right actions.
pub fn card_head(ui: &mut Ui, p: &Pal, title: &str, actions: impl FnOnce(&mut Ui)) {
    let resp = egui::Frame::none()
        .inner_margin(Margin {
            left: 14.0,
            right: 14.0,
            top: 9.0,
            bottom: 9.0,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(strong(title).size(TYPE_BODY).color(p.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    actions(ui);
                });
            });
        });
    hairline_at(ui, p, resp.response.rect.bottom(), p.line2);
}

pub fn card_body(ui: &mut Ui, p: &Pal, pad: Margin, add: impl FnOnce(&mut Ui)) {
    let _ = p;
    egui::Frame::none().inner_margin(pad).show(ui, add);
}

pub fn hairline(ui: &mut Ui, p: &Pal) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::ZERO, p.line2);
}

/// Separator pinned to an absolute y, spanning the current ui width.
pub fn hairline_at(ui: &Ui, p: &Pal, y: f32, color: Color32) {
    let r = ui.max_rect();
    ui.painter().rect_filled(
        Rect::from_min_max(Pos2::new(r.left(), y - 1.0), Pos2::new(r.right(), y)),
        Rounding::ZERO,
        color,
    );
    let _ = p;
}

// -- settings rows ----------------------------------------------------------

/// One row of a settings card: title (+ optional description) left, control
/// right, 16px side padding, 48px minimum height.
pub fn row(
    ui: &mut Ui,
    p: &Pal,
    title: &str,
    desc: Option<&str>,
    last: bool,
    ctl_w: f32,
    add: impl FnOnce(&mut Ui),
) {
    row_colored(ui, p, title, desc, p.text3, last, ctl_w, add);
}

/// Settings row with a caller-chosen description colour (used for inline
/// validation messages such as an invalid port).
#[allow(clippy::too_many_arguments)]
pub fn row_colored(
    ui: &mut Ui,
    p: &Pal,
    title: &str,
    desc: Option<&str>,
    desc_color: Color32,
    last: bool,
    ctl_w: f32,
    add: impl FnOnce(&mut Ui),
) {
    let content_h = if desc.is_some() { 40.0 } else { 28.0 };
    let resp = egui::Frame::none()
        .inner_margin(Margin {
            left: 16.0,
            right: 16.0,
            top: 10.0,
            bottom: 10.0,
        })
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), content_h),
                Layout::left_to_right(Align::Min),
                |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(title).size(TYPE_BODY).color(p.text));
                        if let Some(d) = desc {
                            ui.label(RichText::new(d).size(TYPE_SMALL).color(desc_color));
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(ctl_w, content_h),
                            Layout::right_to_left(Align::Center),
                            add,
                        );
                    });
                },
            );
        });
    if !last {
        hairline_at(ui, p, resp.response.rect.bottom(), p.line2);
    }
}

// -- buttons ----------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// White fill, grey hairline — the default action.
    Outline,
    /// Accent fill, white text.
    Accent,
    /// Danger fill, white text.
    Danger,
    /// Borderless accent text.
    Ghost,
    /// Borderless danger text.
    GhostDanger,
}

/// Auto-width button: label padding is 14px (11px when small).
pub fn button(ui: &mut Ui, p: &Pal, text: &str, kind: Kind, small: bool) -> Response {
    let font = if small { TYPE_SMALL } else { TYPE_CTL };
    let h = if small { BTN_SM_H } else { CTL_H };
    let pad = if small { 11.0 } else { 14.0 };
    let w = text_w(ui, text, font) + pad * 2.0;
    button_sized_enabled(ui, p, text, kind, true, small, w, h)
}

pub fn button_sized(
    ui: &mut Ui,
    p: &Pal,
    text: &str,
    kind: Kind,
    small: bool,
    w: f32,
    h: f32,
) -> Response {
    button_sized_enabled(ui, p, text, kind, true, small, w, h)
}

/// Button with a real disabled state: grey fill/text, hover ignored, click
/// never registers (used by modal validation where an invalid draft cannot be
/// saved).
#[allow(clippy::too_many_arguments)]
pub fn button_sized_enabled(
    ui: &mut Ui,
    p: &Pal,
    text: &str,
    kind: Kind,
    enabled: bool,
    small: bool,
    w: f32,
    h: f32,
) -> Response {
    let font = if small { TYPE_SMALL } else { TYPE_CTL };
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), sense);
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if !enabled {
        let fill = if matches!(kind, Kind::Ghost | Kind::GhostDanger) {
            Color32::TRANSPARENT
        } else if p.dark {
            Color32::from_rgb(0x30, 0x30, 0x30)
        } else {
            Color32::from_rgb(0xe9, 0xe9, 0xe9)
        };
        let stroke = if matches!(kind, Kind::Ghost | Kind::GhostDanger) {
            Stroke::NONE
        } else {
            Stroke::new(1.0_f32, p.line)
        };
        ui.painter().rect(rect, Rounding::same(R_CTL), fill, stroke);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::new(font, FontFamily::Proportional),
            p.text3.gamma_multiply(0.75),
        );
        return resp;
    }
    let (fg, bg, hover, stroke, radius) = match kind {
        Kind::Outline => (
            p.text,
            p.ctl_bg(),
            p.card_hover,
            Stroke::new(1.0_f32, p.line_strong),
            R_CTL,
        ),
        Kind::Accent => (
            Color32::WHITE,
            p.accent,
            p.accent_hover,
            Stroke::NONE,
            R_CTL,
        ),
        Kind::Danger => (
            Color32::WHITE,
            p.danger,
            p.danger_hover,
            Stroke::NONE,
            R_CTL,
        ),
        Kind::Ghost => (
            p.accent,
            Color32::TRANSPARENT,
            if p.dark {
                p.accent_soft
            } else {
                Color32::from_rgb(0xe8, 0xf2, 0xfc)
            },
            Stroke::NONE,
            R_CTL,
        ),
        Kind::GhostDanger => (
            p.danger,
            Color32::TRANSPARENT,
            p.danger_soft,
            Stroke::NONE,
            R_CTL,
        ),
    };
    let fill = if resp.hovered() { hover } else { bg };
    ui.painter()
        .rect(rect, Rounding::same(radius), fill, stroke);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::new(font, FontFamily::Proportional),
        fg,
    );
    resp
}

pub fn text_w_strong(ui: &Ui, text: &str, size: f32) -> f32 {
    ui.fonts(|f| {
        f.layout_no_wrap(
            text.to_owned(),
            FontId::new(size, strong_family()),
            Color32::WHITE,
        )
        .size()
        .x
    })
}

pub fn text_w(ui: &Ui, text: &str, size: f32) -> f32 {
    ui.fonts(|f| {
        f.layout_no_wrap(
            text.to_owned(),
            FontId::new(size, FontFamily::Proportional),
            Color32::WHITE,
        )
        .size()
        .x
    })
}

/// Width of `text` in the monospace face (paths, ports, commands).
pub fn text_w_mono(ui: &Ui, text: &str, size: f32) -> f32 {
    ui.fonts(|f| {
        f.layout_no_wrap(
            text.to_owned(),
            FontId::new(size, FontFamily::Monospace),
            Color32::WHITE,
        )
        .size()
        .x
    })
}

// -- inputs -----------------------------------------------------------------

/// 32px rounded text field; the border turns accent while focused and danger
/// red while the current buffer is invalid (`valid == false`).
pub fn text_input(ui: &mut Ui, p: &Pal, buf: &mut String, w: f32, hint: &str) -> Response {
    text_input_ex(ui, p, buf, w, hint, true)
}

pub fn text_input_ex(
    ui: &mut Ui,
    p: &Pal,
    buf: &mut String,
    w: f32,
    hint: &str,
    valid: bool,
) -> Response {
    let border = if valid { p.line_strong } else { p.danger };
    // The TextEdit itself carries the padding (not an outer Frame margin) so
    // the entire 32px field — including its edges — is clickable for focus.
    let frame = egui::Frame::none()
        .fill(p.ctl_bg())
        .stroke(Stroke::new(1.0_f32, border))
        .rounding(Rounding::same(R_CTL));
    let inner = frame.show(ui, |ui| {
        ui.add_sized(
            Vec2::new(w, CTL_H),
            egui::TextEdit::singleline(buf)
                .frame(false)
                .margin(Margin::symmetric(9.0, 7.0))
                .hint_text(RichText::new(hint).size(TYPE_CTL).color(p.text3))
                .desired_width(w)
                .font(FontId::new(TYPE_CTL, FontFamily::Proportional)),
        )
    });
    let resp = inner.inner;
    let rect = inner.response.rect;
    if resp.has_focus() {
        let ring = if valid { p.accent } else { p.danger };
        ui.painter().rect_stroke(
            rect.expand(1.0),
            Rounding::same(R_CTL + 1.0),
            Stroke::new(2.0_f32, ring.gamma_multiply(0.28)),
        );
        ui.painter()
            .rect_stroke(rect, Rounding::same(R_CTL), Stroke::new(1.0_f32, ring));
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    resp
}

/// ComboBox wearing the mockup's 32px/4px control skin.
pub fn combo<R>(
    ui: &mut Ui,
    p: &Pal,
    id: &str,
    w: f32,
    selected: &str,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let chevron = p.text2;
    egui::ComboBox::from_id_salt(id)
        .width(w)
        // NOTE: ComboBox::height() limits the *menu* height, not the button;
        // passing CTL_H here clipped menus to a single row.
        .height(260.0)
        // A trailing space keeps long values from touching the chevron.
        .selected_text(
            RichText::new(format!("{selected} "))
                .size(TYPE_CTL)
                .color(p.text),
        )
        // egui's default arrow points up; the mockup uses a chevron-down.
        .icon(move |ui, rect, _visuals, _open, _above| {
            let c = rect.center();
            let st = Stroke::new(1.4_f32, chevron);
            ui.painter().line_segment(
                [Pos2::new(c.x - 4.5, c.y - 2.0), Pos2::new(c.x, c.y + 2.5)],
                st,
            );
            ui.painter().line_segment(
                [Pos2::new(c.x + 4.5, c.y - 2.0), Pos2::new(c.x, c.y + 2.5)],
                st,
            );
        })
        .show_ui(ui, add)
        .inner
}

/// 40x20 toggle switch, exactly the mockup's geometry.
pub fn toggle(ui: &mut Ui, p: &Pal, value: &mut bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(40.0, 20.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        *value = !*value;
    }
    let on = *value;
    let r = rect;
    let (fill, stroke) = if on {
        (
            if resp.hovered() {
                p.accent_hover
            } else {
                p.accent
            },
            Stroke::new(
                1.0_f32,
                if resp.hovered() {
                    p.accent_hover
                } else {
                    p.accent
                },
            ),
        )
    } else {
        (
            p.ctl_bg(),
            Stroke::new(1.0_f32, if resp.hovered() { p.text2 } else { p.text3 }),
        )
    };
    ui.painter().rect(r, Rounding::same(10.0), fill, stroke);
    let cx = if on {
        r.right() - 10.0
    } else {
        r.left() + 10.0
    };
    ui.painter().circle_filled(
        Pos2::new(cx, r.center().y),
        6.0,
        if on {
            Color32::WHITE
        } else if p.dark {
            Color32::from_rgb(0xc0, 0xc0, 0xc0)
        } else {
            Color32::from_rgb(0x5d, 0x5d, 0x5d)
        },
    );
    resp
}

// -- rail buttons -----------------------------------------------------------

/// 44x44 navigation tile with the 3px accent indicator when active.
pub fn nav_button(ui: &mut Ui, p: &Pal, ic: Icon, active: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if active {
        ui.painter()
            .rect(rect, Rounding::same(R_CTL), p.wash(), Stroke::NONE);
        let bar = Rect::from_min_size(
            Pos2::new(rect.left() - 8.0, rect.center().y - 9.0),
            Vec2::new(3.0, 18.0),
        );
        ui.painter().rect_filled(bar, Rounding::same(1.5), p.accent);
    } else if resp.hovered() {
        ui.painter()
            .rect(rect, Rounding::same(R_CTL), p.wash(), Stroke::NONE);
    }
    icons::icon_at(
        ui,
        ic,
        Rect::from_center_size(rect.center(), Vec2::splat(26.0)),
        if active { p.text } else { p.text2 },
        1.6,
    );
    resp
}

/// 44x44 service button: outline when stopping, accent when starting.
pub fn svc_button(ui: &mut Ui, p: &Pal, running: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let (fill, stroke, fg) = if running {
        let bg = if resp.hovered() {
            p.card_hover
        } else {
            p.ctl_bg()
        };
        (bg, Stroke::new(1.0_f32, p.line_strong), p.text)
    } else if resp.hovered() {
        (p.accent_hover, Stroke::NONE, Color32::WHITE)
    } else {
        (p.accent, Stroke::NONE, Color32::WHITE)
    };
    ui.painter().rect(rect, Rounding::same(R_CTL), fill, stroke);
    icons::icon_at(
        ui,
        if running { Icon::Stop } else { Icon::Play },
        Rect::from_center_size(rect.center(), Vec2::splat(24.0)),
        fg,
        1.8,
    );
    resp
}

/// 44x44 borderless rail icon (kill daemon).
pub fn rail_icon_button(ui: &mut Ui, p: &Pal, ic: Icon, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter()
            .rect(rect, Rounding::same(R_CTL), p.danger_soft, Stroke::NONE);
    }
    icons::icon_at(
        ui,
        ic,
        Rect::from_center_size(rect.center(), Vec2::splat(24.0)),
        color,
        1.8,
    );
    resp
}

/// 32x32 circular hairline-bordered icon button (refresh NIC).
pub fn icon_button(ui: &mut Ui, p: &Pal, ic: Icon) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(CTL_H), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.painter().circle_filled(
        rect.center(),
        CTL_H * 0.5,
        if resp.hovered() {
            p.card_hover
        } else {
            p.ctl_bg()
        },
    );
    ui.painter().circle_stroke(
        rect.center(),
        CTL_H * 0.5 - 0.5,
        Stroke::new(1.0_f32, p.line_strong),
    );
    icons::icon_at(
        ui,
        ic,
        Rect::from_center_size(rect.center(), Vec2::splat(16.0)),
        p.text,
        1.8,
    );
    resp
}

// -- modal ------------------------------------------------------------------

/// Dim + centered dialog. `body` gets the 22/20/8 padding, `foot` the 22/16/18
/// action strip. Returns true when the dim layer was clicked.
pub fn modal(
    ctx: &egui::Context,
    p: &Pal,
    id: &str,
    width: f32,
    body: impl FnOnce(&mut Ui),
    foot: impl FnOnce(&mut Ui),
) -> bool {
    let screen = ctx.screen_rect();
    let mut dim_clicked = false;
    // Distinct id per dialog: egui remembers an Area's last size, so reusing
    // one id across dialogs of different heights leaves stale blank space.
    egui::Area::new(egui::Id::new(("modal_dim", id)))
        .order(egui::Order::Middle)
        .fixed_pos(Pos2::ZERO)
        .show(ctx, |ui| {
            let (_id, rect) = ui.allocate_space(screen.size());
            ui.painter()
                .rect_filled(rect, Rounding::ZERO, Color32::from_black_alpha(77));
            if ui
                .interact(rect, ui.id().with("dim"), Sense::click())
                .clicked()
            {
                dim_clicked = true;
            }
        });

    egui::Area::new(egui::Id::new(("modal_body", id)))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_width(width);
            egui::Frame::none()
                .fill(p.dlg)
                .stroke(Stroke::new(1.0_f32, p.dlg_line))
                .rounding(Rounding::same(R_CARD))
                .shadow(egui::epaint::Shadow {
                    offset: Vec2::new(0.0, 16.0),
                    blur: 40.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(72),
                })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    egui::Frame::none()
                        .inner_margin(Margin {
                            left: 22.0,
                            right: 22.0,
                            top: 20.0,
                            bottom: 8.0,
                        })
                        .show(ui, body);
                    egui::Frame::none()
                        .inner_margin(Margin {
                            left: 22.0,
                            right: 22.0,
                            top: 0.0,
                            bottom: 18.0,
                        })
                        .show(ui, foot);
                });
        });
    dim_clicked
}

/// Right-aligned dialog action strip.
pub fn dialog_actions(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        add(ui);
    });
}

// -- text helpers -----------------------------------------------------------

/// End-elided string with a trailing ellipsis, measured in pixels so it fills
/// exactly the room the caller has.
pub fn elide_end_px(ui: &Ui, s: &str, max_px: f32, size: f32, mono: bool) -> String {
    let width = |t: &str| {
        if mono {
            text_w_mono(ui, t, size)
        } else {
            text_w(ui, t, size)
        }
    };
    if max_px <= 0.0 {
        return String::new();
    }
    if width(s) <= max_px {
        return s.to_string();
    }
    let ell_w = width("…");
    let chars: Vec<char> = s.chars().collect();
    // Largest prefix whose width plus the ellipsis still fits.
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let head: String = chars[..mid].iter().collect();
        if width(&head) + ell_w <= max_px {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let head: String = chars[..lo].iter().collect();
    format!("{}…", head.trim_end())
}

/// Truncate `s` in the middle so both the root and the leaf stay readable.
///
/// Long Windows paths carry their meaning in the tail (`…\data\share`), so
/// dropping the tail loses more than dropping the middle does.
pub fn elide_middle_px(ui: &Ui, s: &str, max_px: f32, size: f32, mono: bool) -> String {
    let width = |t: &str| {
        if mono {
            text_w_mono(ui, t, size)
        } else {
            text_w(ui, t, size)
        }
    };
    if max_px <= 0.0 {
        return String::new();
    }
    if width(s) <= max_px {
        return s.to_string();
    }
    let ell_w = width("…");
    let budget = (max_px - ell_w).max(0.0);
    // The leaf gets up to 60% of the remaining room.
    let tail_budget = budget * 0.6;
    let head_budget = budget - tail_budget;
    let chars: Vec<char> = s.chars().collect();

    let mut tail = 0usize;
    while tail < chars.len() {
        let cand: String = chars[chars.len() - tail - 1..].iter().collect();
        if width(&cand) > tail_budget {
            break;
        }
        tail += 1;
    }
    let mut head = 0usize;
    while head < chars.len() - tail {
        let cand: String = chars[..head + 1].iter().collect();
        if width(&cand) > head_budget {
            break;
        }
        head += 1;
    }
    if head == 0 && tail == 0 {
        return "…".to_string();
    }
    let head_txt: String = chars[..head].iter().collect();
    let tail_txt: String = chars[chars.len() - tail..].iter().collect();
    format!("{head_txt}…{tail_txt}")
}

pub fn human_uptime(ms: u64) -> String {
    let secs = ms / 1000;
    if secs < 60 {
        format!("{} 秒", secs)
    } else if secs < 3600 {
        format!("{} 分 {} 秒", secs / 60, secs % 60)
    } else {
        format!("{} 时 {} 分", secs / 3600, (secs % 3600) / 60)
    }
}

/// `1284 -> "1,284"`.
// MSRV 1.75: `u64::is_multiple_of` only exists from 1.87.
#[allow(clippy::manual_is_multiple_of)]
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `2411724 -> "2.3 MB"`.
pub fn human_bytes(b: u64) -> String {
    const KB: f64 = 1024.0;
    let f = b as f64;
    if f < KB {
        format!("{} B", b)
    } else if f < KB * KB {
        format!("{:.1} KB", f / KB)
    } else if f < KB * KB * KB {
        format!("{:.1} MB", f / (KB * KB))
    } else {
        format!("{:.2} GB", f / (KB * KB * KB))
    }
}
