//! Vector icons mirroring the SVG set in the mockup (26/24/18/16px).

use eframe::egui::{self, Color32, Pos2, Rect, Response, Rounding, Sense, Stroke, Ui, Vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// Terminal-chevron "run" glyph (rail 操作).
    Run,
    /// Gear / sliders (rail 配置).
    Config,
    /// Stop square.
    Stop,
    /// Play triangle.
    Play,
    /// Power / kill daemon.
    Power,
    /// Check mark (About / info, saved, status ok).
    Check,
    /// Circular arrow (refresh / reload).
    Refresh,
    /// X (close).
    Close,
    /// Warning triangle (InfoBar icon).
    Warn,
    /// Info circle (title-bar About button).
    About,
}

/// Draw an icon into `rect`. Stroke widths track the SVG viewBox (1.6–1.8 at
/// 24px) so the weight matches at every size.
pub fn draw(painter: &egui::Painter, icon: Icon, rect: Rect, color: Color32, stroke_w: f32) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let k = s / 24.0; // SVG unit -> px
    let sw = stroke_w * k;
    let st = Stroke::new(sw.max(1.0), color);
    let p = |x: f32, y: f32| Pos2::new(c.x + (x - 12.0) * k, c.y + (y - 12.0) * k);

    match icon {
        Icon::Run => {
            // Terminal prompt in a rounded frame: readable "操作/控制台" glyph.
            let frame = Rect::from_min_max(p(3.0, 4.5), p(21.0, 19.5));
            painter.rect_stroke(frame, Rounding::same(2.5 * k), st);
            painter.add(egui::Shape::line(
                vec![p(7.0, 9.0), p(10.5, 12.0), p(7.0, 15.0)],
                st,
            ));
            painter.line_segment([p(13.0, 15.0), p(17.0, 15.0)], st);
        }
        Icon::Config => {
            // <circle r=3/> + simplified gear ring
            painter.circle_stroke(c, 3.0 * k, st);
            painter.circle_stroke(c, 7.1 * k, st);
            for i in 0..8 {
                let a = (i as f32) * std::f32::consts::TAU / 8.0 + std::f32::consts::TAU / 16.0;
                painter.line_segment(
                    [
                        Pos2::new(c.x + a.cos() * 7.0 * k, c.y + a.sin() * 7.0 * k),
                        Pos2::new(c.x + a.cos() * 9.4 * k, c.y + a.sin() * 9.4 * k),
                    ],
                    Stroke::new(sw * 1.6, color),
                );
            }
        }
        Icon::Stop => {
            let r = Rect::from_center_size(c, Vec2::splat(12.0 * k));
            painter.rect_filled(r, Rounding::same(1.5 * k), color);
        }
        Icon::Play => {
            let tri = vec![p(8.0, 5.0), p(19.0, 12.0), p(8.0, 19.0)];
            painter.add(egui::Shape::convex_polygon(tri, color, Stroke::NONE));
        }
        Icon::Power => {
            // <path d="M12 3v8"/><path d="M6.5 6.5a8 8 0 1 0 11 0"/>
            painter.line_segment([p(12.0, 3.0), p(12.0, 11.0)], st);
            let r = 8.0 * k;
            let a0 = -60.0_f32.to_radians();
            let a1 = 240.0_f32.to_radians();
            let n = 24;
            let pts: Vec<Pos2> = (0..=n)
                .map(|i| {
                    let a = a0 + (a1 - a0) * (i as f32 / n as f32);
                    Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r)
                })
                .collect();
            painter.add(egui::Shape::line(pts, st));
        }
        Icon::Check => {
            painter.add(egui::Shape::line(
                vec![p(20.0, 6.0), p(9.0, 17.0), p(4.0, 12.0)],
                st,
            ));
        }
        Icon::Refresh => {
            let r = 8.0 * k;
            painter.circle_stroke(c, r, Stroke::new(sw.max(1.0), Color32::TRANSPARENT));
            let a0 = 300.0_f32.to_radians();
            let a1 = 600.0_f32.to_radians();
            let n = 32;
            let pts: Vec<Pos2> = (0..=n)
                .map(|i| {
                    let a = a0 + (a1 - a0) * (i as f32 / n as f32);
                    Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r)
                })
                .collect();
            painter.add(egui::Shape::line(pts, st));
            // arrow head at the open end (top-right)
            let tip = Pos2::new(c.x + (a0.cos()) * r, c.y + a0.sin() * r);
            painter.add(egui::Shape::line(
                vec![p(19.0, 10.0), p(21.0, 3.0), p(14.5, 3.5)],
                Stroke::new(sw.max(1.0), color),
            ));
            painter.circle_filled(tip, 0.01, color);
        }
        Icon::Close => {
            painter.line_segment([p(6.0, 6.0), p(18.0, 18.0)], st);
            painter.line_segment([p(18.0, 6.0), p(6.0, 18.0)], st);
        }
        Icon::Warn => {
            painter.add(egui::Shape::closed_line(
                vec![p(12.0, 3.0), p(2.0, 20.0), p(22.0, 20.0)],
                st,
            ));
            painter.line_segment([p(12.0, 10.0), p(12.0, 14.0)], st);
            painter.circle_filled(p(12.0, 17.0), sw * 0.6, color);
        }
        Icon::About => {
            painter.circle_stroke(c, 9.0 * k, st);
            painter.line_segment([p(12.0, 11.0), p(12.0, 16.0)], st);
            painter.circle_filled(p(12.0, 8.0), sw * 0.6, color);
        }
    }
}

/// Icon sized to `px` and centered in a `px`-square allocation.
pub fn icon(ui: &mut Ui, ic: Icon, px: f32, color: Color32, stroke_w: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(px), Sense::hover());
    draw(ui.painter(), ic, rect, color, stroke_w);
    resp
}

/// Icon drawn inside a caller-provided rect (no allocation).
pub fn icon_at(ui: &Ui, ic: Icon, rect: Rect, color: Color32, stroke_w: f32) {
    draw(ui.painter(), ic, rect, color, stroke_w);
}
