//! Design tokens and the egui style they map onto.
//!
//! Design language follows Windows 11: neutral greys, the system accent,
//! 8px window/card rounding, 4px control rounding, and a three-step type
//! scale (page / body / small).

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Margin, Rounding,
    Stroke, Vec2,
};
use wynd_core::config::Theme;

// -- type scale -------------------------------------------------------------

pub const TYPE_PAGE: f32 = 23.0;
pub const TYPE_BODY: f32 = 15.0;
/// Smallest text allowed anywhere in the UI — small Chinese needs a little
/// more body than Latin: egui rasterises glyphs as greyscale bitmaps without
/// ClearType, so 13px CJK captions looked fuzzy and cramped in screenshots.
pub const TYPE_SMALL: f32 = 13.5;
pub const TYPE_MONO: f32 = 14.0;
pub const TYPE_CODE: f32 = 14.0;
/// Standard control/label text size (formerly scattered 13px literals).
pub const TYPE_CTL: f32 = 14.5;

// -- geometry ---------------------------------------------------------------

pub const R_CARD: f32 = 8.0;
pub const R_CTL: f32 = 4.0;
pub const RAIL_W: f32 = 60.0;
pub const TITLEBAR_H: f32 = 32.0;

/// Fixed width of the page content column. Wide/maximised windows keep this
/// column centred instead of stretching cards and tables until they warp.
pub const CONTENT_W: f32 = 980.0;

/// Every control in the mockup is 32px tall; buttons small are 28.
pub const CTL_H: f32 = 32.0;
pub const BTN_SM_H: f32 = 28.0;

// -- terminal surface (dark in both themes: a console is a console) ---------

pub const TERM_BG: Color32 = Color32::from_rgb(0x0c, 0x0c, 0x0c);
pub const TERM_TEXT: Color32 = Color32::from_rgb(0xd0, 0xd0, 0xd0);
pub const TERM_TIME: Color32 = Color32::from_rgb(0x8a, 0x8a, 0x8a);
pub const TERM_ERR: Color32 = Color32::from_rgb(0xff, 0x8a, 0x8a);
pub const TERM_OK: Color32 = Color32::from_rgb(0x6c, 0xcb, 0x5f);
pub const TERM_DIM: Color32 = Color32::from_rgb(0x9d, 0x9d, 0x9d);
pub const TERM_EMPTY: Color32 = Color32::from_rgb(0x7a, 0x7a, 0x7a);
pub const TERM_SCROLL_TRACK: Color32 = Color32::from_rgb(0x16, 0x16, 0x16);
pub const TERM_SCROLL_HANDLE: Color32 = Color32::from_rgb(0x4a, 0x4a, 0x4a);
pub const TERM_SCROLL_HANDLE_HOVER: Color32 = Color32::from_rgb(0x6a, 0x6a, 0x6a);
pub const TERM_SCROLL_HANDLE_ACTIVE: Color32 = Color32::from_rgb(0x85, 0x85, 0x85);
pub const CODE_BRIGHT: Color32 = Color32::from_rgb(0xe6, 0xe6, 0xe6);
pub const CODE_KW: Color32 = Color32::from_rgb(0x6c, 0xb6, 0xff);
pub const CODE_OPT: Color32 = Color32::from_rgb(0xb8, 0xb8, 0xb8);
pub const CODE_IP: Color32 = Color32::from_rgb(0xdc, 0xdc, 0xaa);

// -- palette ----------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub line: Color32,
    pub line2: Color32,
    pub line_strong: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub danger: Color32,
    pub danger_hover: Color32,
    pub danger_soft: Color32,
    pub warn: Color32,
    pub warn_bg: Color32,
    pub warn_line: Color32,
    pub ok: Color32,
    pub dlg: Color32,
    pub dlg_line: Color32,
    pub dark: bool,
}

impl Pal {
    pub fn light() -> Self {
        Self {
            bg: Color32::from_rgb(0xf3, 0xf3, 0xf3),
            card: Color32::from_rgb(0xfb, 0xfb, 0xfb),
            card_hover: Color32::from_rgb(0xf4, 0xf4, 0xf4),
            line: Color32::from_rgb(0xe5, 0xe5, 0xe5),
            line2: Color32::from_rgb(0xec, 0xec, 0xec),
            line_strong: Color32::from_rgb(0xd6, 0xd6, 0xd6),
            text: Color32::from_rgb(0x1b, 0x1b, 0x1b),
            text2: Color32::from_rgb(0x5d, 0x5d, 0x5d),
            text3: Color32::from_rgb(0x76, 0x76, 0x76),
            accent: Color32::from_rgb(0x00, 0x78, 0xd4),
            accent_hover: Color32::from_rgb(0x00, 0x67, 0xb8),
            accent_soft: Color32::from_rgb(0xea, 0xf4, 0xfd),
            danger: Color32::from_rgb(0xc4, 0x2b, 0x1c),
            danger_hover: Color32::from_rgb(0xa5, 0x23, 0x17),
            danger_soft: Color32::from_rgb(0xfd, 0xec, 0xea),
            warn: Color32::from_rgb(0x9d, 0x5d, 0x00),
            warn_bg: Color32::from_rgb(0xff, 0xf8, 0xe5),
            warn_line: Color32::from_rgb(0xf0, 0xd9, 0xa8),
            ok: Color32::from_rgb(0x0f, 0x7b, 0x0f),
            dlg: Color32::from_rgb(0xf9, 0xf9, 0xf9),
            dlg_line: Color32::from_rgb(0xdc, 0xdc, 0xdc),
            dark: false,
        }
    }

    pub fn dark() -> Self {
        Self {
            bg: Color32::from_rgb(0x20, 0x20, 0x20),
            card: Color32::from_rgb(0x2a, 0x2a, 0x2a),
            card_hover: Color32::from_rgb(0x31, 0x31, 0x31),
            line: Color32::from_rgb(0x3a, 0x3a, 0x3a),
            line2: Color32::from_rgb(0x33, 0x33, 0x33),
            line_strong: Color32::from_rgb(0x4a, 0x4a, 0x4a),
            text: Color32::from_rgb(0xf0, 0xf0, 0xf0),
            text2: Color32::from_rgb(0xc2, 0xc2, 0xc2),
            text3: Color32::from_rgb(0x9a, 0x9a, 0x9a),
            accent: Color32::from_rgb(0x4c, 0xc2, 0xff),
            accent_hover: Color32::from_rgb(0x6c, 0xcf, 0xff),
            accent_soft: Color32::from_rgb(0x10, 0x30, 0x3f),
            danger: Color32::from_rgb(0xff, 0x99, 0xa4),
            danger_hover: Color32::from_rgb(0xff, 0xb3, 0xbb),
            danger_soft: Color32::from_rgb(0x3a, 0x1a, 0x1a),
            warn: Color32::from_rgb(0xe8, 0xc5, 0x47),
            warn_bg: Color32::from_rgb(0x3a, 0x30, 0x14),
            warn_line: Color32::from_rgb(0x5c, 0x4c, 0x1e),
            ok: Color32::from_rgb(0x6c, 0xcb, 0x5f),
            dlg: Color32::from_rgb(0x2b, 0x2b, 0x2b),
            dlg_line: Color32::from_rgb(0x3f, 0x3f, 0x3f),
            dark: true,
        }
    }

    /// Control surface: the mockup keeps inputs pure white on light.
    pub fn ctl_bg(&self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0x2d, 0x2d, 0x2d)
        } else {
            Color32::WHITE
        }
    }

    /// Hairline used as a hover/selection wash.
    pub fn wash(&self) -> Color32 {
        if self.dark {
            Color32::from_white_alpha(14)
        } else {
            Color32::from_black_alpha(14)
        }
    }

    pub fn from_theme(t: Theme) -> Self {
        if resolve_dark(t) {
            Self::dark()
        } else {
            Self::light()
        }
    }
}

/// Resolve `Theme::System` against the Windows "app mode" setting
/// (`AppsUseLightTheme`). Cached briefly because the palette is resolved every
/// frame; changing the Windows theme is picked up within a couple of seconds.
pub fn resolve_dark(t: Theme) -> bool {
    match t {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System => system_prefers_dark(),
    }
}

fn system_prefers_dark() -> bool {
    #[cfg(windows)]
    {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
        let mut g = CACHE.lock().unwrap();
        if let Some((at, dark)) = *g {
            if at.elapsed() < Duration::from_secs(3) {
                return dark;
            }
        }
        let dark = read_apps_use_light_theme()
            .map(|light| !light)
            .unwrap_or(false);
        *g = Some((Instant::now(), dark));
        dark
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
fn read_apps_use_light_theme() -> Option<bool> {
    use std::ffi::c_void;
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            subkey: *const u16,
            value: *const u16,
            flags: u32,
            ty: *mut u32,
            data: *mut c_void,
            size: *mut u32,
        ) -> i32;
    }
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut c_void,
            &mut size,
        )
    };
    if rc == 0 {
        Some(data != 0)
    } else {
        None
    }
}

// -- fonts ------------------------------------------------------------------

/// Semibold family. `RichText::strong()` only recolors, so weights need a real
/// face — this is the family name that carries Segoe UI Semibold.
pub fn strong_family() -> FontFamily {
    FontFamily::Name("strong".into())
}

pub fn strong(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).family(strong_family())
}

/// egui positions every glyph using *its own font's* ascent (plus half the
/// difference in row height), so a CJK fallback whose vertical metrics differ
/// from Segoe UI makes Chinese and Latin sit on different baselines. Measured
/// metrics (units/em, from `hhea`):
///
/// | face | ascent | height |
/// | --- | --- | --- |
/// | Segoe UI | 1.079 | 1.330 |
/// | Microsoft YaHei | 1.058 | 1.320 |
/// | DengXian (等线) | 0.810 | 1.042 |
/// | Consolas | 0.743 | 1.171 |
///
/// With DengXian, Chinese glyphs land ~0.125 * font_size *above* Segoe UI's
/// Latin ones (≈1.8px at 14px) — the "English sticks out downwards" look.
/// Microsoft YaHei is both the native Windows 11 CJK face (fuller strokes, so
/// small greyscale-rasterised text reads much sharper) and within 0.02em of
/// Segoe UI, so mixed text shares one baseline without any tweak.
///
/// `(path, y_offset_factor vs Segoe UI, y_offset_factor vs Consolas)`.
/// `y_offset_factor` is a purely visual shift in units of font size.
const CJK_CANDIDATES: &[(&str, f32, f32)] = &[
    ("C:/Windows/Fonts/msyh.ttc", 0.0, -0.241),
    ("C:/Windows/Fonts/Deng.ttf", 0.125, -0.132),
    ("C:/Windows/Fonts/simhei.ttf", 0.125, -0.132),
];

const CJK_BOLD_CANDIDATES: &[&str] = &[
    "C:/Windows/Fonts/msyhbd.ttc",
    "C:/Windows/Fonts/Dengb.ttf",
    "C:/Windows/Fonts/simhei.ttf",
];

/// Memory-map a system font as a process-lifetime byte slice.
///
/// The previous implementation read `msyh.ttc` + `msyhbd.ttc` (~35 MB) into
/// anonymous heap and leaked them permanently. File mappings are lazy and
/// file-backed: only touched font tables occupy working set, and the pages are
/// reclaimable by Windows instead of counting as private committed memory.
fn map_font(path: &str) -> Option<&'static [u8]> {
    let file = std::fs::File::open(path).ok()?;
    // SAFETY: system font files are not modified while the GUI runs; the
    // mapping is intentionally leaked so egui can borrow it for 'static.
    let map = unsafe { memmap2::MmapOptions::new().map(&file).ok()? };
    let leaked: &'static memmap2::Mmap = Box::leak(Box::new(map));
    let bytes: &'static [u8] = &leaked[..];
    Some(bytes)
}

/// egui ships Latin-only fonts and no weights. Load the real Windows faces:
/// Segoe UI (+ Semibold), Microsoft YaHei for CJK, Consolas for mono.
pub fn install_fonts(ctx: &egui::Context) {
    let face_ui = map_font("C:/Windows/Fonts/segoeui.ttf");
    let face_sb = map_font("C:/Windows/Fonts/seguisb.ttf");
    let face_mono = map_font("C:/Windows/Fonts/consola.ttf");

    let cjk = CJK_CANDIDATES
        .iter()
        .find_map(|(p, ui_shift, mono_shift)| map_font(p).map(|b| (b, *ui_shift, *mono_shift)));
    let face_cjk_b = CJK_BOLD_CANDIDATES.iter().find_map(|p| map_font(p));

    // A `.ttc` is a font collection; face 0 is the regular/bold YaHei face.
    let mut fonts = FontDefinitions::default();
    for (key, bytes) in [("ui", face_ui), ("ui_sb", face_sb), ("mono", face_mono)] {
        if let Some(b) = bytes {
            fonts
                .font_data
                .insert(key.to_owned(), FontData::from_static(b));
        }
    }
    let cjk_shift = cjk.as_ref().map(|(_, s, _)| *s).unwrap_or(0.0);
    if let Some((bytes, ui_shift, mono_shift)) = cjk {
        // Both entries borrow the same mapped face; no extra copy is made.
        let tweak = |factor: f32| FontTweak {
            y_offset_factor: factor,
            ..Default::default()
        };
        fonts.font_data.insert(
            "cjk".to_owned(),
            FontData::from_static(bytes).tweak(tweak(ui_shift)),
        );
        // Consolas has a much smaller ascent than any CJK face; CJK glyphs in
        // terminal rows need their own FontData with a different shift.
        fonts.font_data.insert(
            "cjk_mono".to_owned(),
            FontData::from_static(bytes).tweak(tweak(mono_shift)),
        );
    }
    if let Some(b) = face_cjk_b {
        // The bold face shares its regular counterpart's metrics.
        let shift = cjk_shift;
        fonts.font_data.insert(
            "cjk_b".to_owned(),
            FontData::from_static(b).tweak(FontTweak {
                y_offset_factor: shift,
                ..Default::default()
            }),
        );
    }

    let has_ui = fonts.font_data.contains_key("ui");
    let has_sb = fonts.font_data.contains_key("ui_sb");
    let has_mono = fonts.font_data.contains_key("mono");
    let has_cjk = fonts.font_data.contains_key("cjk");
    let has_cjk_b = fonts.font_data.contains_key("cjk_b");
    let has_cjk_mono = fonts.font_data.contains_key("cjk_mono");

    // Proportional: Segoe UI first, CJK as fallback.
    if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
        if has_ui {
            list.insert(0, "ui".to_owned());
        }
        if has_cjk {
            list.push("cjk".to_owned());
        }
    }
    // Monospace: Consolas, then CJK (terminal rows print Chinese too).
    if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
        if has_mono {
            list.insert(0, "mono".to_owned());
        }
        if has_cjk_mono {
            list.push("cjk_mono".to_owned());
        } else if has_cjk {
            list.push("cjk".to_owned());
        }
    }
    // Semibold: a real 600 weight where the OS provides one.
    let mut sb: Vec<String> = Vec::new();
    if has_sb {
        sb.push("ui_sb".to_owned());
    } else if has_ui {
        sb.push("ui".to_owned());
    }
    if has_cjk_b {
        sb.push("cjk_b".to_owned());
    } else if has_cjk {
        sb.push("cjk".to_owned());
    }
    if let Some(list) = fonts.families.get(&FontFamily::Proportional) {
        sb.extend(list.iter().cloned());
    }
    fonts.families.insert(strong_family(), sb);

    ctx.set_fonts(fonts);
}

/// Push the palette into egui's visuals + spacing.
pub fn apply_style(ctx: &egui::Context, p: &Pal) {
    ctx.style_mut(|s| {
        s.visuals = if p.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        let v = &mut s.visuals;
        v.override_text_color = Some(p.text);
        v.panel_fill = p.bg;
        v.window_fill = p.dlg;
        v.extreme_bg_color = p.ctl_bg();
        v.faint_bg_color = p.card;
        v.hyperlink_color = p.accent;
        v.selection.bg_fill = p.accent_soft;
        v.selection.stroke = Stroke::new(1.0_f32, p.accent);
        v.window_rounding = Rounding::same(R_CARD);
        v.menu_rounding = Rounding::same(R_CTL);
        v.window_stroke = Stroke::new(1.0_f32, p.line);
        v.popup_shadow = egui::epaint::Shadow {
            offset: Vec2::ZERO,
            blur: 12.0,
            spread: 0.0,
            color: Color32::from_black_alpha(40),
        };

        v.widgets.noninteractive.bg_fill = p.bg;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.line);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text2);
        v.widgets.noninteractive.rounding = Rounding::same(R_CTL);

        v.widgets.inactive.bg_fill = p.ctl_bg();
        v.widgets.inactive.weak_bg_fill = p.ctl_bg();
        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.line_strong);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
        v.widgets.inactive.rounding = Rounding::same(R_CTL);

        v.widgets.hovered.bg_fill = p.card_hover;
        v.widgets.hovered.weak_bg_fill = p.card_hover;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.text3);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
        v.widgets.hovered.rounding = Rounding::same(R_CTL);

        v.widgets.active.bg_fill = if p.dark {
            Color32::from_rgb(0x38, 0x38, 0x38)
        } else {
            Color32::from_rgb(0xe6, 0xe6, 0xe6)
        };
        v.widgets.active.weak_bg_fill = v.widgets.active.bg_fill;
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.text3);
        v.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text);
        v.widgets.active.rounding = Rounding::same(R_CTL);

        // ComboBox paints its frame from `widgets.open` while the popup is
        // open; leaving it at egui's default produced a borderless grey field.
        v.widgets.open.bg_fill = p.card_hover;
        v.widgets.open.weak_bg_fill = p.card_hover;
        v.widgets.open.bg_stroke = Stroke::new(1.0_f32, p.accent);
        v.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.text);
        v.widgets.open.rounding = Rounding::same(R_CTL);
        v.widgets.open.expansion = 0.0;

        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(12.0, 5.0);
        s.spacing.interact_size = Vec2::new(44.0, CTL_H);
        s.spacing.menu_margin = Margin::same(6.0);
        s.spacing.scroll.bar_width = 8.0;
        s.spacing.scroll.floating = true;

        s.text_styles = [
            (
                egui::TextStyle::Heading,
                FontId::new(TYPE_PAGE, FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Body,
                FontId::new(TYPE_BODY, FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Button,
                FontId::new(TYPE_BODY, FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Small,
                FontId::new(TYPE_SMALL, FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Monospace,
                FontId::new(TYPE_MONO, FontFamily::Monospace),
            ),
        ]
        .into();
    });
}
