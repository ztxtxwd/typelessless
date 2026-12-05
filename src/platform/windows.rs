//! Windows platform glue.

use std::ffi::c_void;
use std::thread;

use gpui_kit::{App, Window};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMNCRP_DISABLED, DWMSBT_NONE, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE,
    DWMWA_NCRENDERING_POLICY, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND,
};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetCursorPos, GetWindowLongPtrW, GetWindowRect, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindowAsync, GWL_EXSTYLE, GWL_STYLE, HWND_TOPMOST,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_HIDE, SW_SHOW, WS_CAPTION, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use super::HudGeometry;

pub fn setup_app(_cx: &mut App) {}

pub fn ensure_accessibility_permission() -> bool {
    true
}

// ── HUD window ───────────────────────────────────────────────────────────

pub fn configure_hud_window(window: &Window) -> Option<isize> {
    let hwnd = raw_hwnd(window)?;
    unsafe {
        let hwnd = hwnd as HWND;
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            ex_style | WS_EX_NOACTIVATE as isize | WS_EX_TOOLWINDOW as isize,
        );
        disable_dwm_background(hwnd);
        disable_composition_accent(hwnd);
    }
    Some(hwnd)
}

/// Show the HUD on the monitor under the cursor. Windows dispatches the Win32
/// messages synchronously, so the work runs on a helper thread to avoid
/// re-entering the GPUI App borrow that the state change runs inside.
pub fn present_hud(handle: isize, geometry: HudGeometry) {
    thread::spawn(move || unsafe {
        show_hud_impl(handle, geometry);
    });
}

pub fn dismiss_hud(handle: isize) {
    thread::spawn(move || unsafe {
        ShowWindowAsync(handle as HWND, SW_HIDE);
    });
}

fn raw_hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttributeData {
    attribute: u32,
    data: *mut c_void,
    size: usize,
}

type SetWindowCompositionAttributeFn =
    unsafe extern "system" fn(HWND, *mut WindowCompositionAttributeData) -> i32;

/// GPUI asks DWM for an "accent" transparent background. On Windows 11 that can
/// render as a translucent white card behind the window content, which would
/// show around the pill. Turn the accent off so the DirectComposition surface
/// composites with true per-pixel alpha.
unsafe fn disable_composition_accent(hwnd: HWND) {
    let mut accent = AccentPolicy {
        accent_state: 0, // ACCENT_DISABLED
        accent_flags: 0,
        gradient_color: 0,
        animation_id: 0,
    };
    let mut data = WindowCompositionAttributeData {
        attribute: 0x13, // WCA_ACCENT_POLICY
        data: &mut accent as *mut _ as *mut _,
        size: std::mem::size_of::<AccentPolicy>(),
    };
    let user32: Vec<u16> = "user32.dll\0".encode_utf16().collect();
    let module = GetModuleHandleW(user32.as_ptr());
    if !module.is_null() {
        let name = b"SetWindowCompositionAttribute\0";
        if let Some(proc) = GetProcAddress(module, name.as_ptr()) {
            let set_window_composition_attribute: SetWindowCompositionAttributeFn =
                std::mem::transmute(proc);
            let _ = set_window_composition_attribute(hwnd, &mut data);
        }
    }
}

/// DWM paints its own backdrop, rounded corners, border and shadow around the
/// window. The pill supplies all of its visuals, so strip the platform chrome.
unsafe fn disable_dwm_background(hwnd: HWND) {
    let nc_rendering = DWMNCRP_DISABLED;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_NCRENDERING_POLICY as u32,
        &nc_rendering as *const _ as *const _,
        std::mem::size_of_val(&nc_rendering) as u32,
    );
    let backdrop = DWMSBT_NONE;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_SYSTEMBACKDROP_TYPE as u32,
        &backdrop as *const _ as *const _,
        std::mem::size_of_val(&backdrop) as u32,
    );
    let corners = DWMWCP_DONOTROUND;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE as u32,
        &corners as *const _ as *const _,
        std::mem::size_of_val(&corners) as u32,
    );
    let border: u32 = DWMWA_COLOR_NONE;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_BORDER_COLOR as u32,
        &border as *const _ as *const _,
        std::mem::size_of_val(&border) as u32,
    );
}

unsafe fn show_hud_impl(handle: isize, geometry: HudGeometry) {
    const MONITOR_DEFAULTTONEAREST_FLAG: u32 = MONITOR_DEFAULTTONEAREST;
    let hwnd = handle as HWND;
    let scale = geometry.scale_factor;

    let mut cursor: POINT = std::mem::zeroed();
    GetCursorPos(&mut cursor);
    let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST_FLAG);

    let mut monitor_info: MONITORINFO = std::mem::zeroed();
    monitor_info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut monitor_info) == 0 {
        return;
    }
    let work = monitor_info.rcMonitor;
    let monitor_width = work.right - work.left;
    let monitor_height = work.bottom - work.top;

    let content_width = (geometry.width * scale).round() as i32;
    let content_height = (geometry.height * scale).round() as i32;
    let bottom_margin = (monitor_height as f32 * 0.05).round() as i32;

    let x = work.left + (monitor_width - content_width) / 2;
    let y = work.top + monitor_height
        - bottom_margin
        - (geometry.reference_height * scale / 2.0).round() as i32
        - content_height / 2;

    // GPUI windows carry an invisible resize frame; size the outer window so
    // the client area is exactly the requested logical rectangle.
    let mut window_rect: RECT = std::mem::zeroed();
    let mut client_rect: RECT = std::mem::zeroed();
    GetWindowRect(hwnd, &mut window_rect);
    GetClientRect(hwnd, &mut client_rect);
    let mut client_origin = POINT { x: 0, y: 0 };
    ClientToScreen(hwnd, &mut client_origin);
    let frame_left = client_origin.x - window_rect.left;
    let frame_top = client_origin.y - window_rect.top;
    let frame_width = (window_rect.right - window_rect.left) - client_rect.right;
    let frame_height = (window_rect.bottom - window_rect.top) - client_rect.bottom;

    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        x - frame_left,
        y - frame_top,
        content_width + frame_width,
        content_height + frame_height,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
}

// ── Settings window ──────────────────────────────────────────────────────

/// Add the native caption to the GPUI settings window and return its HWND.
pub fn prepare_settings_window(window: &mut Window) -> Option<isize> {
    let hwnd = raw_hwnd(window)?;
    unsafe {
        let hwnd = hwnd as HWND;
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        if style & WS_CAPTION as isize == 0 {
            SetWindowLongPtrW(hwnd, GWL_STYLE, style | WS_CAPTION as isize);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    Some(hwnd)
}

pub fn present_settings_window(handle: isize) {
    thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        unsafe {
            ShowWindowAsync(handle as HWND, SW_SHOW);
            SetForegroundWindow(handle as HWND);
        }
    });
}

// ── Foreground focus + Unicode text injection ────────────────────────────

type Hwnd = *mut c_void;
type Dword = u32;
type Bool = i32;

#[link(name = "user32")]
extern "system" {
    fn GetForegroundWindow() -> Hwnd;
    fn GetWindowThreadProcessId(hwnd: Hwnd, lpdwProcessId: *mut Dword) -> Dword;
    #[link_name = "SetForegroundWindow"]
    fn SetForegroundWindowRaw(hwnd: Hwnd) -> Bool;
    fn IsWindow(hwnd: Hwnd) -> Bool;
    fn IsWindowVisible(hwnd: Hwnd) -> Bool;
    fn IsIconic(hwnd: Hwnd) -> Bool;
    fn EnumWindows(lpEnumFunc: extern "system" fn(Hwnd, isize) -> Bool, lParam: isize) -> Bool;
    fn AttachThreadInput(idAttach: Dword, idAttachTo: Dword, fAttach: Bool) -> Bool;
    fn BringWindowToTop(hwnd: Hwnd) -> Bool;
    fn ShowWindow(hwnd: Hwnd, nCmdShow: i32) -> Bool;
    fn GetWindowTextW(hwnd: Hwnd, lpString: *mut u16, nMaxCount: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> Dword;
}

fn window_title(hwnd: Hwnd) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        String::from("<no-title>")
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

fn pid_of(hwnd: Hwnd) -> u32 {
    let mut pid: Dword = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid as *mut Dword) };
    pid
}

/// PID of the currently-foreground window, or `-1`.
pub fn get_frontmost_pid() -> i32 {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            log::debug!("[focus/win] GetForegroundWindow returned NULL");
            return -1;
        }
        let pid = pid_of(hwnd);
        log::debug!(
            "[focus/win] foreground hwnd={:p}, pid={}, title={:?}",
            hwnd,
            pid,
            window_title(hwnd)
        );
        pid as i32
    }
}

#[repr(C)]
struct FindCtx {
    target_pid: u32,
    found: Hwnd,
}

extern "system" fn enum_proc(hwnd: Hwnd, lparam: isize) -> Bool {
    unsafe {
        let ctx = &mut *(lparam as *mut FindCtx);
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        if pid_of(hwnd) == ctx.target_pid {
            ctx.found = hwnd;
            return 0;
        }
        1
    }
}

/// Bring an application to the foreground by PID. Uses `AttachThreadInput` so
/// `SetForegroundWindow` succeeds even when our process is not the foreground
/// owner.
pub fn activate_pid(pid: i32) {
    if pid <= 0 {
        log::debug!("[focus/win] activate_pid: skipping invalid pid={pid}");
        return;
    }
    unsafe {
        let mut ctx = FindCtx {
            target_pid: pid as u32,
            found: std::ptr::null_mut(),
        };
        EnumWindows(enum_proc, &mut ctx as *mut FindCtx as isize);

        if ctx.found.is_null() {
            log::debug!("[focus/win] activate_pid({pid}): no visible top-level window found");
            return;
        }
        if IsWindow(ctx.found) == 0 {
            log::debug!("[focus/win] activate_pid({pid}): hwnd no longer valid");
            return;
        }

        let target_thread = GetWindowThreadProcessId(ctx.found, std::ptr::null_mut());
        let our_thread = GetCurrentThreadId();
        let attached = !(target_thread == 0 || target_thread == our_thread)
            && AttachThreadInput(our_thread, target_thread, 1) != 0;

        // Only restore if minimised — SW_RESTORE on a fullscreen window forces
        // it out of fullscreen.
        let was_minimised = IsIconic(ctx.found) != 0;
        if was_minimised {
            ShowWindow(ctx.found, 9);
        }
        BringWindowToTop(ctx.found);
        let ok = SetForegroundWindowRaw(ctx.found) != 0;

        if attached {
            AttachThreadInput(our_thread, target_thread, 0);
        }

        log::debug!(
            "[focus/win] activate_pid({pid}) -> hwnd={:p}, title={:?}, minimised={}, SetForegroundWindow={}",
            ctx.found,
            window_title(ctx.found),
            was_minimised,
            ok
        );
    }
}

/// Inject text into the currently focused control via Unicode key events.
/// Windows injects Unicode with SendInput and has nothing to restore.
pub struct PasteCleanup;

pub fn paste_text(text: &str, _target_pid: i32) -> Result<PasteCleanup, String> {
    use enigo::{Enigo, Keyboard, Settings};

    let started = std::time::Instant::now();
    log::debug!(
        "[paste] (unicode-keys) enter: text_len={} chars",
        text.chars().count()
    );
    log::debug!(
        "[paste] foreground pid at injection time: {}",
        get_frontmost_pid()
    );

    let mut enigo =
        Enigo::new(&Settings::default()).map_err(|e| format!("Enigo init error: {e}"))?;
    enigo
        .text(text)
        .map_err(|e| format!("Text injection error: {e}"))?;

    log::debug!(
        "[paste] (unicode-keys) done in {}ms",
        started.elapsed().as_millis()
    );
    Ok(PasteCleanup)
}

pub fn finish_paste(_cleanup: PasteCleanup) {}

/// Windows injects Unicode text rather than a shortcut chord, so physically
/// held modifiers do not affect the paste.
pub fn modifiers_released() -> bool {
    true
}
