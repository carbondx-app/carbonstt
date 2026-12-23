use std::path::Path;
use tauri::{PhysicalPosition, PhysicalSize, Position, Size, WebviewWindow};

pub const MIN_OVERLAY_WIDTH: u32 = 360;
/// The one-line layout is this low; the window's own minimum guards the normal one.
pub const MIN_OVERLAY_HEIGHT: u32 = 40;
const DEFAULT_MARGIN_LOGICAL: f64 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Format geometry as `"WxH+X+Y"` (handles negative coordinates cleanly, e.g. `720x148+-1280+820`).
pub fn format_overlay_geometry(x: i32, y: i32, width: u32, height: u32) -> String {
    format!("{width}x{height}+{x}+{y}")
}

/// Parse geometry from `"WxH+X+Y"`.
pub fn parse_overlay_geometry(raw: &str) -> Option<OverlayGeometry> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (w_str, rest) = trimmed.split_once('x')?;
    let mut parts = rest.split('+');
    let h_str = parts.next()?;
    let x_str = parts.next()?;
    let y_str = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let width = w_str.parse::<u32>().ok()?;
    let height = h_str.parse::<u32>().ok()?;
    let x = x_str.parse::<i32>().ok()?;
    let y = y_str.parse::<i32>().ok()?;
    if width < 100 || height < 30 {
        return None;
    }
    Some(OverlayGeometry {
        x,
        y,
        width: width.max(MIN_OVERLAY_WIDTH),
        height: height.max(MIN_OVERLAY_HEIGHT),
    })
}

/// Ensure the overlay window never steals keyboard focus when clicked or dragged,
/// so Ctrl+V / Unicode injection always lands in the user's target application.
#[cfg(target_os = "windows")]
pub fn make_overlay_non_activating(window: &WebviewWindow) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, SetWindowLongW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };

    let hwnd = HWND(window.hwnd().map_err(|e| e.to_string())?.0);

    unsafe {
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE);
        SetWindowLongW(
            hwnd,
            GWL_EXSTYLE,
            style | (WS_EX_NOACTIVATE.0 as i32) | (WS_EX_TOOLWINDOW.0 as i32),
        );
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );

        // The page draws the rounded border itself; a system one would show as a second outline.
        let pref = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const _,
            std::mem::size_of_val(&pref) as u32,
        );

        let border: u32 = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const _ as *const _,
            std::mem::size_of_val(&border) as u32,
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod panel {
    use objc2::define_class;
    use objc2_app_kit::NSPanel;

    define_class!(
        /// Only a non-activating `NSPanel` can be clicked without activating its application.
        #[unsafe(super(NSPanel))]
        #[name = "CarbonsttOverlayPanel"]
        pub struct OverlayPanel;

        impl OverlayPanel {
            #[unsafe(method(canBecomeKeyWindow))]
            fn can_become_key_window(&self) -> bool {
                false
            }

            #[unsafe(method(canBecomeMainWindow))]
            fn can_become_main_window(&self) -> bool {
                false
            }
        }
    );
}

/// Must run on the main thread.
#[cfg(target_os = "macos")]
pub fn make_overlay_non_activating(window: &WebviewWindow) -> Result<(), String> {
    use objc2::runtime::AnyObject;
    use objc2::ClassType;
    use objc2_app_kit::{NSPanel, NSWindowCollectionBehavior, NSWindowStyleMask};

    let ptr = window.ns_window().map_err(|e| e.to_string())?;
    let class = panel::OverlayPanel::class();
    // SAFETY: `ptr` is the live NSWindow behind `window`, which exists until the app exits.
    // NSPanel is an NSWindow subclass, and the size check keeps its fields inside the object.
    unsafe {
        let object = &*ptr.cast::<AnyObject>();
        if object.class().instance_size() < class.instance_size() {
            return Err("window object is too small to become a panel".into());
        }
        AnyObject::set_class(object, class);
        let panel = &*ptr.cast::<NSPanel>();
        panel.setStyleMask(panel.styleMask() | NSWindowStyleMask::NonactivatingPanel);
        panel.setHidesOnDeactivate(false);
        // Stay visible on every Space, including over full-screen applications.
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
    }
    Ok(())
}

/// `focusable: false` in tauri.conf.json already sets the GTK hint.
#[cfg(target_os = "linux")]
pub fn make_overlay_non_activating(_window: &WebviewWindow) -> Result<(), String> {
    Ok(())
}

/// True in a native Wayland session, where global shortcuts and synthetic keys are restricted.
#[cfg(target_os = "linux")]
pub fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

/// Wayland does not let an application place its windows or keep them on top, so the overlay
/// runs through XWayland when available. Call before any window or thread is created.
#[cfg(target_os = "linux")]
pub fn prefer_x11_windows() {
    let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    if is_wayland() && has_x11 && std::env::var_os("GDK_BACKEND").is_none() {
        std::env::set_var("GDK_BACKEND", "x11");
    }
}

/// Show a notification from the tray icon. This works for a portable app, unlike toasts, which
/// need an installed one.
#[cfg(target_os = "windows")]
pub fn notify_started(tray: &tauri::tray::TrayIcon, message: &str) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_INFO, NIIF_NOSOUND, NIIF_USER, NIM_MODIFY, NOTIFYICONDATAW,
    };

    fn fill(target: &mut [u16], text: &str) {
        // The zeroed last element ends the string.
        let room = target.len() - 1;
        for (slot, unit) in target[..room].iter_mut().zip(text.encode_utf16()) {
            *slot = unit;
        }
    }

    let hwnd = tray
        .with_inner_tray_icon(|inner| inner.window_handle() as usize)
        .map_err(|e| e.to_string())?;
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(hwnd as *mut _),
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_USER | NIIF_NOSOUND,
        ..Default::default()
    };
    fill(&mut data.szInfoTitle, "carbonstt is running");
    fill(&mut data.szInfo, message);
    // The library numbers its icons from 1 but does not tell which number this one got.
    let shown = (1..=16).any(|id| {
        data.uID = id;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() }
    });
    if shown {
        Ok(())
    } else {
        Err("Windows did not accept it".into())
    }
}

#[cfg(not(target_os = "windows"))]
pub fn notify_started(_tray: &tauri::tray::TrayIcon, _message: &str) -> Result<(), String> {
    Ok(())
}

/// Return the work area (excluding taskbar/dock) of the monitor holding the active foreground
/// window, falling back to the cursor monitor and then the primary monitor.
#[cfg(target_os = "windows")]
pub fn active_monitor_work_area(window: &WebviewWindow) -> Option<ScreenRect> {
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO,
        MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow};

    let self_hwnd = window.hwnd().ok().map(|h| HWND(h.0));

    unsafe {
        let fg = GetForegroundWindow();
        let monitor = if !fg.is_invalid() && Some(fg) != self_hwnd {
            MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)
        } else {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTOPRIMARY)
            }
        };

        if monitor.is_invalid() {
            return None;
        }

        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }

        let rc = info.rcWork;
        Some(ScreenRect {
            x: rc.left,
            y: rc.top,
            width: rc.right - rc.left,
            height: rc.bottom - rc.top,
        })
    }
}

#[cfg(not(target_os = "windows"))]
pub fn active_monitor_work_area(window: &WebviewWindow) -> Option<ScreenRect> {
    let monitor = window
        .cursor_position()
        .ok()
        .and_then(|p| window.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| window.current_monitor().ok().flatten())
        .or_else(|| window.primary_monitor().ok().flatten())?;
    let area = monitor.work_area();
    Some(ScreenRect {
        x: area.position.x,
        y: area.position.y,
        width: area.size.width as i32,
        height: area.size.height as i32,
    })
}

/// Return the bounding rectangle of the virtual screen across all monitors.
#[cfg(target_os = "windows")]
pub fn virtual_screen_rect() -> Option<ScreenRect> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };

    unsafe {
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if width <= 0 || height <= 0 {
            return None;
        }
        Some(ScreenRect {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            width,
            height,
        })
    }
}

#[cfg(not(target_os = "windows"))]
pub fn virtual_screen_rect() -> Option<ScreenRect> {
    None
}

fn rects_overlap_enough(a: ScreenRect, b: ScreenRect, min_w: i32, min_h: i32) -> bool {
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    (right - left) >= min_w && (bottom - top) >= min_h
}

/// Whether enough of `overlay` is on `monitor` to grab it. The top edge must be on it too.
fn reachable_on(overlay: ScreenRect, monitor: ScreenRect) -> bool {
    let min_w = overlay.width.min(64);
    let min_h = overlay.height.min(32);
    rects_overlap_enough(overlay, monitor, min_w, min_h)
        && overlay.y >= monitor.y - 8
        && overlay.y < monitor.y + monitor.height - min_h
}

/// Validate that a candidate overlay rectangle intersects a live monitor (avoiding dead zones
/// on unplugged displays or L-shaped multi-monitor setups).
pub fn is_rect_visible_on_screen(
    window: &WebviewWindow,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> bool {
    let candidate = ScreenRect {
        x,
        y,
        width: width as i32,
        height: height as i32,
    };

    if let Ok(monitors) = window.available_monitors() {
        if !monitors.is_empty() {
            return monitors.into_iter().any(|m| {
                let pos = m.position();
                let size = m.size();
                reachable_on(
                    candidate,
                    ScreenRect {
                        x: pos.x,
                        y: pos.y,
                        width: size.width as i32,
                        height: size.height as i32,
                    },
                )
            });
        }
    }

    if let Some(vs) = virtual_screen_rect() {
        return reachable_on(candidate, vs);
    }

    true
}

/// Position the overlay on the active monitor according to `default_position`
/// (`bottom`, `top`, `top-left`, `top-right`, `bottom-left`, `bottom-right`, `center`).
pub fn position_overlay_default(window: &WebviewWindow, default_position: &str) -> Result<(), String> {
    let area = active_monitor_work_area(window).or_else(|| {
        window.primary_monitor().ok().flatten().map(|m| ScreenRect {
            x: m.position().x,
            y: m.position().y,
            width: m.size().width as i32,
            height: m.size().height as i32,
        })
    });
    let Some(area) = area else {
        return Ok(());
    };

    let size = window.outer_size().map_err(|e| e.to_string())?;
    let scale = window.scale_factor().unwrap_or(1.0);
    let margin = (DEFAULT_MARGIN_LOGICAL * scale).round() as i32;
    let win_w = size.width as i32;
    let win_h = size.height as i32;

    let (x, y) = match default_position.trim().to_lowercase().as_str() {
        "top" => (area.x + (area.width - win_w) / 2, area.y + margin),
        "top-left" => (area.x + margin, area.y + margin),
        "top-right" => (area.x + area.width - win_w - margin, area.y + margin),
        "bottom-left" => (
            area.x + margin,
            area.y + area.height - win_h - margin,
        ),
        "bottom-right" => (
            area.x + area.width - win_w - margin,
            area.y + area.height - win_h - margin,
        ),
        "center" => (
            area.x + (area.width - win_w) / 2,
            area.y + (area.height - win_h) / 2,
        ),
        _ => (
            area.x + (area.width - win_w) / 2,
            area.y + area.height - win_h - margin,
        ),
    };

    let clamped_x = x.max(area.x).min(area.x + (area.width - win_w).max(0));
    let clamped_y = y.max(area.y).min(area.y + (area.height - win_h).max(0));

    window
        .set_position(Position::Physical(PhysicalPosition {
            x: clamped_x,
            y: clamped_y,
        }))
        .map_err(|e| e.to_string())
}

/// Restore saved overlay geometry if enabled and visible on screen, otherwise place at default
/// position on the active monitor.
pub fn restore_or_position_overlay(
    window: &WebviewWindow,
    remember_geometry: bool,
    saved_geometry: &str,
    default_position: &str,
) -> Result<(), String> {
    if remember_geometry {
        if let Some(geom) = parse_overlay_geometry(saved_geometry) {
            if is_rect_visible_on_screen(window, geom.x, geom.y, geom.width, geom.height) {
                let _ = window.set_size(Size::Physical(PhysicalSize {
                    width: geom.width,
                    height: geom.height,
                }));
                window
                    .set_position(Position::Physical(PhysicalPosition {
                        x: geom.x,
                        y: geom.y,
                    }))
                    .map_err(|e| e.to_string())?;
                return Ok(());
            }
            tracing::info!(
                "Saved overlay geometry '{}' is off-screen; falling back to active monitor",
                saved_geometry
            );
        }
    }

    position_overlay_default(window, default_position)
}

/// Move the overlay to its default position if a monitor or resolution change left it off screen.
pub fn bring_overlay_on_screen(window: &WebviewWindow, default_position: &str) -> Result<(), String> {
    let position = window.outer_position().map_err(|e| e.to_string())?;
    let size = window.outer_size().map_err(|e| e.to_string())?;
    if is_rect_visible_on_screen(window, position.x, position.y, size.width, size.height) {
        return Ok(());
    }
    tracing::info!("The overlay is off screen; moving it to the active monitor");
    position_overlay_default(window, default_position)
}

/// Show or hide without taking keyboard focus from the application being dictated into.
/// Must run on the main thread.
pub fn set_overlay_visible(window: &WebviewWindow, visible: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE};
        let hwnd = window.hwnd().map_err(|e| e.to_string())?;
        let command = if visible { SW_SHOWNOACTIVATE } else { SW_HIDE };
        unsafe {
            let _ = ShowWindow(windows::Win32::Foundation::HWND(hwnd.0 as _), command);
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let ptr = window.ns_window().map_err(|e| e.to_string())?;
        // SAFETY: the live NSWindow behind `window`; callers are on the main thread.
        let ns_window = unsafe { &*ptr.cast::<objc2_app_kit::NSWindow>() };
        if visible {
            // Plain ordering would leave it behind the active application.
            ns_window.orderFrontRegardless();
        } else {
            ns_window.orderOut(None);
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let result = if visible { window.show() } else { window.hide() };
        result.map_err(|e| e.to_string())
    }
}

/// Whether a window of another application, other than the desktop or taskbar, has focus.
#[cfg(target_os = "windows")]
pub fn other_app_focused() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId,
    };
    let mut class = [0u16; 64];
    let mut process = 0;
    let length = unsafe {
        let window = GetForegroundWindow();
        if window.is_invalid() {
            return false;
        }
        GetWindowThreadProcessId(window, Some(&mut process));
        GetClassNameW(window, &mut class)
    };
    let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
    let shell = ["Progman", "WorkerW", "Shell_TrayWnd"].contains(&class.as_str());
    process != std::process::id() && !shell
}

/// A window text can be inserted into.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AppWindow {
    /// Program file name, such as `notepad.exe`.
    pub app: String,
    pub title: String,
}

#[cfg(target_os = "windows")]
fn describe_window(window: windows::Win32::Foundation::HWND) -> Option<AppWindow> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowTextW, GetWindowThreadProcessId};

    let mut title = [0u16; 512];
    let mut path = [0u16; 1024];
    let mut path_length = path.len() as u32;
    let mut process = 0;
    let title_length = unsafe {
        GetWindowThreadProcessId(window, Some(&mut process));
        if process == 0 || process == std::process::id() {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let named = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut path_length,
        );
        let _ = CloseHandle(handle);
        named.ok()?;
        GetWindowTextW(window, &mut title)
    };
    let path = String::from_utf16_lossy(&path[..path_length as usize]);
    Some(AppWindow {
        app: path.rsplit('\\').next().unwrap_or_default().to_string(),
        title: String::from_utf16_lossy(&title[..title_length.max(0) as usize]),
    })
}

/// The window that will receive the text, if it can be identified.
#[cfg(target_os = "windows")]
pub fn focused_window() -> Option<AppWindow> {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let window = unsafe { GetForegroundWindow() };
    (!window.is_invalid()).then(|| describe_window(window)).flatten()
}

/// Open windows of other applications, for choosing one in Settings.
#[cfg(target_os = "windows")]
pub fn open_windows() -> Vec<AppWindow> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongW, GetWindowTextLengthW, IsWindowVisible, GWL_EXSTYLE,
        WS_EX_TOOLWINDOW,
    };

    unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the vector below, which outlives the enumeration.
        let list = unsafe { &mut *(list.0 as *mut Vec<HWND>) };
        let listed = unsafe {
            IsWindowVisible(window).as_bool()
                && GetWindowTextLengthW(window) > 0
                && GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
        };
        if listed {
            list.push(window);
        }
        true.into()
    }

    let mut handles: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut handles as *mut _ as isize)) };
    let mut windows: Vec<AppWindow> = handles.into_iter().filter_map(describe_window).collect();
    windows.sort_by_key(|w| (w.app.to_lowercase(), w.title.to_lowercase()));
    windows.dedup();
    windows
}

#[cfg(not(target_os = "windows"))]
pub fn focused_window() -> Option<AppWindow> {
    None
}

#[cfg(not(target_os = "windows"))]
pub fn open_windows() -> Vec<AppWindow> {
    Vec::new()
}

/// Logical height of the one-line overlay.
const COMPACT_HEIGHT: f64 = 48.0;
const NORMAL_HEIGHT: f64 = 112.0;
const DEFAULT_WIDTH: f64 = 720.0;

/// Give the overlay the height of its layout, keeping its width and lower edge.
pub fn apply_overlay_layout(window: &WebviewWindow, compact: bool) -> Result<(), String> {
    use tauri::LogicalSize;
    let text = |e: tauri::Error| e.to_string();
    let scale = window.scale_factor().map_err(text)?;
    let (size, position) = (
        window.outer_size().map_err(text)?,
        window.outer_position().map_err(text)?,
    );
    let height = if compact { COMPACT_HEIGHT } else { NORMAL_HEIGHT };
    let minimum = if compact { 40.0 } else { 84.0 };
    let pixels = (height * scale).round() as u32;
    window
        .set_min_size(Some(LogicalSize::new(360.0, minimum)))
        .map_err(text)?;
    window
        .set_size(Size::Physical(PhysicalSize {
            width: size.width,
            height: pixels,
        }))
        .map_err(text)?;
    window
        .set_position(Position::Physical(PhysicalPosition {
            x: position.x,
            y: position.y + size.height as i32 - pixels as i32,
        }))
        .map_err(text)
}

/// Give the overlay its default size and position again.
pub fn reset_overlay(window: &WebviewWindow, compact: bool, default_position: &str) -> Result<(), String> {
    let height = if compact { COMPACT_HEIGHT } else { NORMAL_HEIGHT };
    window
        .set_size(tauri::LogicalSize::new(DEFAULT_WIDTH, height))
        .map_err(|e| e.to_string())?;
    position_overlay_default(window, default_position)
}

/// Not known here; the caller then asks the user to pick the window.
#[cfg(not(target_os = "windows"))]
pub fn other_app_focused() -> bool {
    false
}

/// Open a directory in the platform's native file manager.
pub fn open_path_in_file_manager(path: &Path) -> Result<(), String> {
    let _ = std::fs::create_dir_all(path);
    open_in_default_app(path)
}

/// Open a directory or web address with whatever the system uses for it.
pub fn open_in_default_app(target: impl AsRef<std::ffi::OsStr>) -> Result<(), String> {
    let target = target.as_ref();
    let program = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(target)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to open {target:?}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAPTOP: ScreenRect = ScreenRect { x: 0, y: 0, width: 1920, height: 1080 };

    fn overlay_at(x: i32, y: i32) -> ScreenRect {
        ScreenRect { x, y, width: 1080, height: 168 }
    }

    #[test]
    fn overlay_left_on_a_removed_monitor_is_not_reachable() {
        assert!(!reachable_on(overlay_at(1380, 1884), LAPTOP));
        assert!(!reachable_on(overlay_at(-1280, 400), LAPTOP));
    }

    #[test]
    fn overlay_partly_past_a_side_edge_is_still_reachable() {
        assert!(reachable_on(overlay_at(1800, 800), LAPTOP));
        assert!(!reachable_on(overlay_at(1900, 800), LAPTOP));
    }
}
