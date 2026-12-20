//! System tray icon (Windows): left click restores the window, right click
//! opens a compact menu with 显示 / 关闭 / 退出 (退出 stops the daemon too).
//!
//! The tray is owned by the GUI process; the daemon stays independent.

use std::sync::mpsc::{self, Receiver};

/// User actions surfaced by the tray icon to the egui update loop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayEvent {
    /// Bring the main window back.
    Show,
    /// Hide the main window; the GUI process and the daemon keep running.
    Hide,
    /// Stop the daemon and exit the GUI.
    Quit,
}

/// Find this process's main egui window. Re-showing must be done directly
/// with Win32 because eframe stops ticking while the viewport is hidden.
#[cfg(windows)]
fn app_window() -> Option<isize> {
    use std::sync::OnceLock;
    static HWND: OnceLock<Option<isize>> = OnceLock::new();
    *HWND.get_or_init(|| unsafe {
        type EnumProc = unsafe extern "system" fn(isize, isize) -> i32;
        extern "system" {
            fn EnumWindows(cb: EnumProc, lparam: isize) -> i32;
            fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
            fn GetWindowTextLengthW(hwnd: isize) -> i32;
            fn GetWindowTextW(hwnd: isize, buf: *mut u16, max: i32) -> i32;
            fn GetCurrentProcessId() -> u32;
        }
        struct Ctx {
            pid: u32,
            found: Option<isize>,
        }
        unsafe extern "system" fn cb(hwnd: isize, lparam: isize) -> i32 {
            let ctx = &mut *(lparam as *mut Ctx);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == ctx.pid {
                let n = GetWindowTextLengthW(hwnd);
                if n > 0 {
                    let mut buf = vec![0u16; (n + 1) as usize];
                    let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), n + 1);
                    if len > 0
                        && String::from_utf16_lossy(&buf[..len as usize]) == wynd_core::meta::NAME
                    {
                        ctx.found = Some(hwnd);
                        return 0;
                    }
                }
            }
            1
        }
        let mut ctx = Ctx {
            pid: GetCurrentProcessId(),
            found: None,
        };
        EnumWindows(cb, &mut ctx as *mut Ctx as isize);
        ctx.found
    })
}

/// Hide the app window from the tray callback.
///
/// Like [`wake_app_window`], this is done synchronously with Win32: the tray
/// menu callback runs inside the Win32 menu message loop, and relying solely
/// on a queued egui `Visible(false)` command left the window visible whenever
/// the UI loop was not ticking.
#[cfg(windows)]
fn hide_app_window(hwnd: Option<isize>) {
    let Some(hwnd) = hwnd else { return };
    extern "system" {
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    }
    unsafe {
        ShowWindow(hwnd, 0); // SW_HIDE
    }
}

/// Show / restore / foreground the app window from the tray callback.
#[cfg(windows)]
fn wake_app_window(hwnd: Option<isize>) {
    let Some(hwnd) = hwnd else { return };
    extern "system" {
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn SetWindowPos(
            hwnd: isize,
            insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
    }
    unsafe {
        ShowWindow(hwnd, 5); // SW_SHOW
        ShowWindow(hwnd, 9); // SW_RESTORE
        SetWindowPos(hwnd, 0, 0, 0, 0, 0, 0x0001 | 0x0002); // NOSIZE|NOMOVE, HWND_TOP
        SetForegroundWindow(hwnd);
    }
}

#[cfg(windows)]
pub struct Tray {
    _icon: tray_icon::TrayIcon,
    rx: Receiver<TrayEvent>,
}

#[cfg(windows)]
impl Tray {
    pub fn new(ctx: &eframe::egui::Context) -> Option<Self> {
        use std::sync::Arc;
        use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
        use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

        // Load the multi-size icon embedded by build.rs (RT_GROUP_ICON #1) at
        // the system tray's small-icon size, so 100/150/200% DPI stay crisp.
        let icon = Icon::from_resource(1, None).ok()?;

        let show = MenuItem::with_id("show", "显示", true, None);
        let hide = MenuItem::with_id("hide", "关闭", true, None);
        // Short label keeps the native popup menu narrow; still stops the
        // daemon before exiting (TrayEvent::Quit -> shutdown_daemon).
        let quit = MenuItem::with_id("quit", "退出", true, None);
        let menu =
            Menu::with_items(&[&show, &hide, &PredefinedMenuItem::separator(), &quit]).ok()?;

        let (tx, rx) = mpsc::channel();
        let hwnd = app_window();

        // Handlers fire from the Win32 message pump (main thread). Re-show the
        // window synchronously here, then let egui sync its viewport state.
        let click_tx = tx.clone();
        let click_ctx = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            let show = matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            );
            if show {
                wake_app_window(hwnd);
                let _ = click_tx.send(TrayEvent::Show);
                click_ctx.request_repaint();
            }
        }));

        let menu_tx = tx.clone();
        let menu_ctx = ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let action = match event.id().0.as_str() {
                "show" => Some(TrayEvent::Show),
                "hide" => Some(TrayEvent::Hide),
                "quit" => Some(TrayEvent::Quit),
                _ => None,
            };
            if let Some(action) = action {
                // Only "show" and "quit" bring the window forward — hiding it
                // must not flash it back on screen.
                if action == TrayEvent::Hide {
                    hide_app_window(hwnd);
                } else {
                    wake_app_window(hwnd);
                }
                let _ = menu_tx.send(action);
                menu_ctx.request_repaint();
            }
        })));

        let icon = TrayIconBuilder::new()
            .with_id(wynd_core::meta::TRAY_ID)
            .with_icon(icon)
            .with_tooltip(wynd_core::meta::NAME)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(true)
            .build()
            .ok()?;

        Some(Self { _icon: icon, rx })
    }

    pub fn drain(&self) -> Vec<TrayEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }
}

#[cfg(windows)]
impl Drop for Tray {
    fn drop(&mut self) {
        // Remove the icon from the notification area synchronously (the
        // TrayIcon itself also unregisters on drop).
        tray_icon::TrayIconEvent::set_event_handler::<fn(tray_icon::TrayIconEvent)>(None);
        tray_icon::menu::MenuEvent::set_event_handler(None);
    }
}

#[cfg(not(windows))]
pub struct Tray;

#[cfg(not(windows))]
impl Tray {
    pub fn new(_ctx: &eframe::egui::Context) -> Option<Self> {
        None
    }

    pub fn drain(&self) -> Vec<TrayEvent> {
        Vec::new()
    }
}
