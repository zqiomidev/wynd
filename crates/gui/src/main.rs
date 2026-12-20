//! Wynd GUI — an egui/eframe shell over the daemon's loopback IPC.
//!
//! Release builds use the Windows GUI subsystem so launching from Explorer
//! does not flash a console window; debug builds keep the console for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//!
//! Module layout:
//! * [`theme`]    design tokens, palette, fonts, egui style
//! * [`icons`]    painter-drawn vector icons (no icon font)
//! * [`widgets`]  cards, rows, buttons, inputs, modal shell
//! * [`shell`]    custom title bar, navigation rail, resize hit-testing
//! * [`page_run`] page 1 · 操作
//! * [`page_config`] page 2 · 配置
//! * [`dialogs`]  About / kill / export modals
//! * [`worker`]   background status poller and log tail
//!
//! The window is undecorated so the title bar can host the 关于 button next to
//! the caption buttons.

mod app;
mod dialogs;
mod icons;
mod page_config;
mod page_run;
mod shell;
mod theme;
mod tray;
mod widgets;
mod worker;

fn main() -> eframe::Result<()> {
    // Same artwork as the embedded .ico / tray icon, used for the taskbar and
    // Alt-Tab entries of this window.
    let icon = eframe::egui::IconData {
        rgba: include_bytes!("../assets/app_icon.rgba").to_vec(),
        width: 256,
        height: 256,
    };
    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1080.0, 720.0])
            // 960 keeps the NIC / share pickers on one row without clipping.
            .with_min_inner_size([960.0, 620.0])
            .with_decorations(false)
            .with_app_id(wynd_core::meta::NAME)
            .with_icon(std::sync::Arc::new(icon))
            .with_title(wynd_core::meta::NAME),
        ..Default::default()
    };

    eframe::run_native(
        wynd_core::meta::NAME,
        native_options,
        Box::new(|cc| {
            theme::install_fonts(&cc.egui_ctx);
            Ok(Box::new(app::GuiApp::new()))
        }),
    )
}
