//! Focus restore + text injection, ported from the final Tauri backend.
//!
//! Windows injects Unicode characters directly (`enigo.text`) instead of using
//! clipboard + Ctrl+V, which is brittle in editors that remap paste or route
//! key events to child windows. Focus is captured before recording and restored
//! before injection.

use std::ffi::c_void;

type Hwnd = *mut c_void;
type Dword = u32;
type Bool = i32;

#[link(name = "user32")]
extern "system" {
    fn GetForegroundWindow() -> Hwnd;
    fn GetWindowThreadProcessId(hwnd: Hwnd, lpdwProcessId: *mut Dword) -> Dword;
    fn SetForegroundWindow(hwnd: Hwnd) -> Bool;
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
        let ok = SetForegroundWindow(ctx.found) != 0;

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
pub fn paste_text(text: &str) -> Result<(), String> {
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
    Ok(())
}
