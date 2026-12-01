//! macOS platform glue: AppKit HUD presentation, settings activation,
//! NSWorkspace focus restore, CGEvent Unicode injection and the Accessibility
//! permission prompt.
//!
//! AppKit calls must happen on the main thread. All entry points here are
//! called from GPUI state changes (main thread), unlike the Windows module
//! which dispatches window work to a helper thread.

// FFI-shaped identifiers mirror the Objective-C / CoreFoundation names.
#![allow(non_upper_case_globals, clippy::upper_case_acronyms)]

use std::ffi::{c_char, c_void};
use std::ptr;

use gpui_kit::{ActivationPolicy, App, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::HudGeometry;

#[repr(C)]
#[derive(Clone, Copy)]
struct NSPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NSSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NSRect {
    origin: NSPoint,
    size: NSSize,
}

extern "C" {
    fn objc_getClass(name: *const c_char) -> *mut c_void;
    fn sel_registerName(name: *const c_char) -> *mut c_void;
    fn objc_msgSend();
}

type Msg0 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
type MsgUsize = unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void;
type MsgI32 = unsafe extern "C" fn(*mut c_void, *mut c_void, i32) -> *mut c_void;
type MsgVoid0 = unsafe extern "C" fn(*mut c_void, *mut c_void);
type MsgVoidI8 = unsafe extern "C" fn(*mut c_void, *mut c_void, i8);
type MsgVoidPtr = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
type MsgBoolUsize = unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> i8;
type MsgCount = unsafe extern "C" fn(*mut c_void, *mut c_void) -> usize;
type MsgRect = unsafe extern "C" fn(*mut c_void, *mut c_void) -> NSRect;
type MsgPoint = unsafe extern "C" fn(*mut c_void, *mut c_void) -> NSPoint;
type MsgSetFrame = unsafe extern "C" fn(*mut c_void, *mut c_void, NSRect, i8);
type MsgPid = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;

unsafe fn sel(name: &[u8]) -> *mut c_void {
    sel_registerName(name.as_ptr() as *const c_char)
}

unsafe fn msg0(obj: *mut c_void, name: &[u8]) -> *mut c_void {
    let f: Msg0 = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name))
}

unsafe fn msg_usize(obj: *mut c_void, name: &[u8], value: usize) -> *mut c_void {
    let f: MsgUsize = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name), value)
}

unsafe fn msg_i32(obj: *mut c_void, name: &[u8], value: i32) -> *mut c_void {
    let f: MsgI32 = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name), value)
}

unsafe fn msg_void0(obj: *mut c_void, name: &[u8]) {
    let f: MsgVoid0 = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name))
}

unsafe fn msg_void_i8(obj: *mut c_void, name: &[u8], value: i8) {
    let f: MsgVoidI8 = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name), value)
}

unsafe fn msg_void_ptr(obj: *mut c_void, name: &[u8], value: *mut c_void) {
    let f: MsgVoidPtr = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name), value)
}

unsafe fn msg_bool_usize(obj: *mut c_void, name: &[u8], value: usize) -> i8 {
    let f: MsgBoolUsize = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name), value)
}

unsafe fn msg_count(obj: *mut c_void, name: &[u8]) -> usize {
    let f: MsgCount = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name))
}

unsafe fn msg_rect(obj: *mut c_void, name: &[u8]) -> NSRect {
    let f: MsgRect = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name))
}

unsafe fn msg_point(obj: *mut c_void, name: &[u8]) -> NSPoint {
    let f: MsgPoint = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name))
}

unsafe fn msg_set_frame(obj: *mut c_void, rect: NSRect, display: i8) {
    let f: MsgSetFrame = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(b"setFrame:display:\0"), rect, display)
}

/// Accessory activation policy: the app lives in the menu bar (tray) without a
/// Dock icon or a main menu, but can still show the settings window.
pub fn setup_app(cx: &mut App) {
    cx.set_activation_policy(ActivationPolicy::Accessory);
}

pub fn ensure_accessibility_permission() -> bool {
    use std::ffi::c_void;

    #[repr(C)]
    struct CFDictionaryKeyCallBacks {
        _opaque: [u8; 0],
    }
    #[repr(C)]
    struct CFDictionaryValueCallBacks {
        _opaque: [u8; 0],
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFDictionaryCreate(
            allocator: *const c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            num_values: isize,
            key_callbacks: *const CFDictionaryKeyCallBacks,
            value_callbacks: *const CFDictionaryValueCallBacks,
        ) -> *const c_void;
        fn CFStringCreateWithCString(
            allocator: *const c_void,
            c_str: *const i8,
            encoding: u32,
        ) -> *const c_void;
        fn CFRelease(cf: *const c_void);

        static kCFBooleanTrue: *const c_void;
        static kCFTypeDictionaryKeyCallBacks: CFDictionaryKeyCallBacks;
        static kCFTypeDictionaryValueCallBacks: CFDictionaryValueCallBacks;
    }

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    unsafe {
        let key = CFStringCreateWithCString(
            std::ptr::null(),
            b"AXTrustedCheckOptionPrompt\0".as_ptr() as *const i8,
            K_CF_STRING_ENCODING_UTF8,
        );
        let keys = [key];
        let values = [kCFBooleanTrue];
        let dict = CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        let trusted = AXIsProcessTrustedWithOptions(dict);
        CFRelease(dict);
        CFRelease(key);
        trusted
    }
}

/// NSWindow for a GPUI window (via its NSView).
fn ns_window(window: &Window) -> Option<*mut c_void> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    let view = handle.ns_view.as_ptr();
    unsafe {
        let ns_window = msg0(view, b"window\0");
        (!ns_window.is_null()).then_some(ns_window)
    }
}

// ── HUD window ───────────────────────────────────────────────────────────

pub fn configure_hud_window(window: &Window) -> Option<isize> {
    let window = ns_window(window)?;
    unsafe {
        // GPUI already creates a non-activating NSPanel at popup level with
        // CanJoinAllSpaces | FullScreenAuxiliary, and sets the transparent
        // background. Two things remain for a tray HUD: keep it visible when
        // the accessory app is not active, and suppress the panel's rectangular
        // system shadow (the pill paints its own).
        msg_void_i8(window, b"setHidesOnDeactivate:\0", 0);
        msg_void_i8(window, b"setHasShadow:\0", 0);
    }
    Some(window as isize)
}

/// AppKit is main-thread only; callers run on the GPUI main thread.
pub fn present_hud(handle: isize, geometry: HudGeometry) {
    let window = handle as *mut c_void;
    if window.is_null() {
        return;
    }
    unsafe {
        let screen = screen_under_mouse();
        let width = geometry.width as f64;
        let height = geometry.height as f64;
        // Pill centre stays at 5% of the screen height plus half the original
        // 90 px window height; the enlarged window is centred on the same point.
        let bottom_margin = screen.size.height * 0.05;
        let x = screen.origin.x + (screen.size.width - width) / 2.0;
        let y = screen.origin.y + bottom_margin + (geometry.reference_height as f64 - height) / 2.0;
        msg_set_frame(
            window,
            NSRect {
                origin: NSPoint { x, y },
                size: NSSize { width, height },
            },
            1,
        );
        msg_void0(window, b"orderFrontRegardless\0");
    }
}

pub fn dismiss_hud(handle: isize) {
    let window = handle as *mut c_void;
    if !window.is_null() {
        unsafe {
            msg_void_ptr(window, b"orderOut:\0", ptr::null_mut());
        }
    }
}

fn screen_under_mouse() -> NSRect {
    unsafe {
        let mouse = msg_point(
            objc_getClass(b"NSEvent\0".as_ptr() as *const c_char),
            b"mouseLocation\0",
        );
        let screens = msg0(
            objc_getClass(b"NSScreen\0".as_ptr() as *const c_char),
            b"screens\0",
        );
        let count = msg_count(screens, b"count\0");
        for index in 0..count {
            let screen = msg_usize(screens, b"objectAtIndex:\0", index);
            let frame = msg_rect(screen, b"frame\0");
            let x_range = frame.origin.x..(frame.origin.x + frame.size.width);
            let y_range = frame.origin.y..(frame.origin.y + frame.size.height);
            if x_range.contains(&mouse.x) && y_range.contains(&mouse.y) {
                return frame;
            }
        }
        // No screen contains the cursor (or no screens): use the primary one.
        let primary = msg_usize(screens, b"objectAtIndex:\0", 0);
        msg_rect(primary, b"frame\0")
    }
}

// ── Settings window ──────────────────────────────────────────────────────

pub fn prepare_settings_window(window: &mut Window) -> Option<isize> {
    ns_window(window).map(|window| window as isize)
}

pub fn present_settings_window(handle: isize) {
    let window = handle as *mut c_void;
    if window.is_null() {
        return;
    }
    unsafe {
        msg_void_ptr(window, b"makeKeyAndOrderFront:\0", ptr::null_mut());
        let app = msg0(
            objc_getClass(b"NSApplication\0".as_ptr() as *const c_char),
            b"sharedApplication\0",
        );
        if !app.is_null() {
            msg_void_i8(app, b"activateIgnoringOtherApps:\0", 1);
        }
    }
}

// ── Foreground focus + Unicode text injection ────────────────────────────

pub fn get_frontmost_pid() -> i32 {
    unsafe {
        let workspace = msg0(
            objc_getClass(b"NSWorkspace\0".as_ptr() as *const c_char),
            b"sharedWorkspace\0",
        );
        let app = msg0(workspace, b"frontmostApplication\0");
        if app.is_null() {
            return -1;
        }
        let f: MsgPid = std::mem::transmute(objc_msgSend as *const ());
        f(app, sel(b"processIdentifier\0"))
    }
}

pub fn activate_pid(pid: i32) {
    if pid <= 0 {
        return;
    }
    unsafe {
        let app = msg_i32(
            objc_getClass(b"NSRunningApplication\0".as_ptr() as *const c_char),
            b"runningApplicationWithProcessIdentifier:\0",
            pid,
        );
        if !app.is_null() {
            // NSApplicationActivateIgnoringOtherApps = 2
            let _: i8 = msg_bool_usize(app, b"activateWithOptions:\0", 2);
        }
    }
}

pub fn paste_text(text: &str) -> Result<(), String> {
    use core_graphics::event::{CGEvent, CGEventTapLocation};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

    let started = std::time::Instant::now();
    log::debug!(
        "[paste] (cg-unicode) enter: text_len={} chars",
        text.chars().count()
    );

    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .map_err(|_| "Failed to create CGEventSource".to_string())?;

    // A single event carrying the whole string as Unicode. CG dispatches it
    // like an IME commit, bypassing the clipboard and Cmd+V entirely.
    let key_down = CGEvent::new_keyboard_event(source.clone(), 0, true)
        .map_err(|_| "Failed to create key down event".to_string())?;
    key_down.set_string(text);
    key_down.post(CGEventTapLocation::HID);

    let key_up = CGEvent::new_keyboard_event(source, 0, false)
        .map_err(|_| "Failed to create key up event".to_string())?;
    key_up.set_string(text);
    key_up.post(CGEventTapLocation::HID);

    log::debug!(
        "[paste] (cg-unicode) done in {}ms",
        started.elapsed().as_millis()
    );
    Ok(())
}
