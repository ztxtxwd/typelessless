//! macOS platform glue: AppKit HUD presentation, settings activation,
//! NSWorkspace focus restore, clipboard + Cmd+V text injection and the
//! Accessibility permission prompt.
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
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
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
type MsgIsize = unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize;
type MsgPtrPtr = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void;
type MsgVoidPtrPtr = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void);
type MsgBoolPtrPtr = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void) -> i8;
type MsgPtrBytes =
    unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void, usize) -> *mut c_void;
type MsgInitString =
    unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void, usize, usize) -> *mut c_void;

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

unsafe fn msg_ptr_ptr(obj: *mut c_void, name: &[u8], value: *mut c_void) -> *mut c_void {
    let f: MsgPtrPtr = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name), value)
}

unsafe fn msg_isize(obj: *mut c_void, name: &[u8]) -> isize {
    let f: MsgIsize = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(name))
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
            c"AXTrustedCheckOptionPrompt".as_ptr(),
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
        let rect = NSRect {
            origin: NSPoint { x, y },
            size: NSSize { width, height },
        };
        msg_set_frame(window, rect, 1);
        msg_void0(window, b"orderFrontRegardless\0");
        // AppKit constrains a frame to NSScreen.visibleFrame when the window is
        // ordered on screen (the shadow window's bottom padding reaches into
        // the Dock), but not when setFrame: runs on an already-visible window.
        // Re-apply the target frame after ordering front, otherwise the HUD
        // appears at the constrained height and then drops when the next state
        // update presents it again. Both calls happen before the next draw, so
        // the constrained position is never composited.
        msg_set_frame(window, rect, 1);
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
        let mouse = msg_point(objc_getClass(c"NSEvent".as_ptr()), b"mouseLocation\0");
        let screens = msg0(objc_getClass(c"NSScreen".as_ptr()), b"screens\0");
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
            objc_getClass(c"NSApplication".as_ptr()),
            b"sharedApplication\0",
        );
        if !app.is_null() {
            msg_void_i8(app, b"activateIgnoringOtherApps:\0", 1);
        }
    }
}

// ── Foreground focus + text injection ────────────────────────────────────

pub fn get_frontmost_pid() -> i32 {
    unsafe {
        let workspace = msg0(objc_getClass(c"NSWorkspace".as_ptr()), b"sharedWorkspace\0");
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
            objc_getClass(c"NSRunningApplication".as_ptr()),
            b"runningApplicationWithProcessIdentifier:\0",
            pid,
        );
        if !app.is_null() {
            // NSApplicationActivateIgnoringOtherApps = 2
            let _: i8 = msg_bool_usize(app, b"activateWithOptions:\0", 2);
        }
    }
}

// ── Clipboard text injection ─────────────────────────────────────────────
//
// Synthetic key events that carry a Unicode string (CGEventKeyboardSetUnicode-
// String) are advisory: Apple documents that frameworks may ignore the string
// and derive text from the virtual keycode, and Chromium/Electron does exactly
// that, so dictating into Electron apps produced no text. Paste through the
// clipboard with a synthetic Cmd+V instead. NSPasteboard is AppKit and must be
// touched on the main thread, so paste_text/finish_paste run there (the
// dictation flow calls them from the GPUI foreground executor) and the delay
// between them is a background timer, never a main-thread sleep.

type PasteboardSnapshot = Vec<Vec<(String, Vec<u8>)>>;

/// Previous pasteboard contents, restored once the target has read the paste.
pub struct PasteCleanup {
    snapshot: PasteboardSnapshot,
    change_count: isize,
}

unsafe fn with_autorelease_pool<T>(work: impl FnOnce() -> T) -> T {
    let pool = objc_autoreleasePoolPush();
    let value = work();
    objc_autoreleasePoolPop(pool);
    value
}

unsafe fn general_pasteboard() -> *mut c_void {
    msg0(
        objc_getClass(c"NSPasteboard".as_ptr()),
        b"generalPasteboard\0",
    )
}

unsafe fn ns_string(value: &str) -> *mut c_void {
    let string = msg0(objc_getClass(c"NSString".as_ptr()), b"alloc\0");
    let init: MsgInitString = std::mem::transmute(objc_msgSend as *const ());
    init(
        string,
        sel(b"initWithBytes:length:encoding:\0"),
        value.as_ptr().cast(),
        value.len(),
        // NSUTF8StringEncoding
        4,
    )
}

unsafe fn ns_string_value(string: *mut c_void) -> String {
    let utf8 = msg0(string, b"UTF8String\0") as *const c_char;
    if utf8.is_null() {
        String::new()
    } else {
        std::ffi::CStr::from_ptr(utf8)
            .to_string_lossy()
            .into_owned()
    }
}

unsafe fn ns_data(bytes: &[u8]) -> *mut c_void {
    let create: MsgPtrBytes = std::mem::transmute(objc_msgSend as *const ());
    create(
        objc_getClass(c"NSData".as_ptr()),
        sel(b"dataWithBytes:length:\0"),
        bytes.as_ptr().cast(),
        bytes.len(),
    )
}

unsafe fn release(object: *mut c_void) {
    msg_void0(object, b"release\0");
}

/// Copy every item and representation off the general pasteboard.
unsafe fn capture_pasteboard() -> PasteboardSnapshot {
    let pasteboard = general_pasteboard();
    let items = msg0(pasteboard, b"pasteboardItems\0");
    let mut snapshot = Vec::new();
    if items.is_null() {
        return snapshot;
    }
    for item_index in 0..msg_count(items, b"count\0") {
        let item = msg_usize(items, b"objectAtIndex:\0", item_index);
        let types = msg0(item, b"types\0");
        let mut representations = Vec::new();
        for type_index in 0..msg_count(types, b"count\0") {
            let kind = msg_usize(types, b"objectAtIndex:\0", type_index);
            let data = msg_ptr_ptr(item, b"dataForType:\0", kind);
            if data.is_null() {
                continue;
            }
            let length = msg_count(data, b"length\0");
            let bytes = msg0(data, b"bytes\0") as *const u8;
            if bytes.is_null() || length == 0 {
                continue;
            }
            representations.push((
                ns_string_value(kind),
                std::slice::from_raw_parts(bytes, length).to_vec(),
            ));
        }
        if !representations.is_empty() {
            snapshot.push(representations);
        }
    }
    snapshot
}

/// Replace the pasteboard contents with `text`; returns the change count after
/// the write, or `None` if the write failed.
unsafe fn write_pasteboard_text(text: &str) -> Option<isize> {
    let pasteboard = general_pasteboard();
    let _ = msg_isize(pasteboard, b"clearContents\0");
    let value = ns_string(text);
    let plain_text = ns_string("public.utf8-plain-text");
    let set_string: MsgBoolPtrPtr = std::mem::transmute(objc_msgSend as *const ());
    let written = set_string(pasteboard, sel(b"setString:forType:\0"), value, plain_text) != 0;
    release(value);
    release(plain_text);
    written.then(|| msg_isize(pasteboard, b"changeCount\0"))
}

unsafe fn restore_pasteboard(snapshot: &PasteboardSnapshot) {
    let pasteboard = general_pasteboard();
    let _ = msg_isize(pasteboard, b"clearContents\0");
    if snapshot.is_empty() {
        return;
    }
    let items = msg0(objc_getClass(c"NSMutableArray".as_ptr()), b"array\0");
    for representations in snapshot {
        let item = msg0(objc_getClass(c"NSPasteboardItem".as_ptr()), b"alloc\0");
        let item = msg0(item, b"init\0");
        for (kind, bytes) in representations {
            let data = ns_data(bytes);
            let kind = ns_string(kind);
            let set_data: MsgVoidPtrPtr = std::mem::transmute(objc_msgSend as *const ());
            set_data(item, sel(b"setData:forType:\0"), data, kind);
            release(kind);
        }
        msg_void_ptr(items, b"addObject:\0", item);
        release(item);
    }
    msg_void_ptr(pasteboard, b"writeObjects:\0", items);
}

unsafe fn pasteboard_change_count() -> isize {
    msg_isize(general_pasteboard(), b"changeCount\0")
}

/// Write `text` to the pasteboard and post a synthetic Cmd+V. Must run on the
/// main thread (NSPasteboard is AppKit). The returned [`PasteCleanup`] restores
/// the previous pasteboard contents once the target has read the paste.
pub fn paste_text(text: &str) -> Result<PasteCleanup, String> {
    use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

    let started = std::time::Instant::now();
    log::debug!(
        "[paste] (clipboard) enter: text_len={} chars",
        text.chars().count()
    );

    // Synthesised events are silently dropped without Accessibility trust, so
    // fail loudly instead of reporting a paste that never happened.
    if !unsafe { AXIsProcessTrusted() } {
        log::warn!("[paste] blocked: accessibility permission not granted");
        return Err(
            "Accessibility permission is not granted. Enable Typelessless under \
             System Settings → Privacy & Security → Accessibility, then restart \
             the app."
                .to_string(),
        );
    }

    // Build the key events before touching the clipboard, so a failure here
    // leaves the pasteboard alone.
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .map_err(|_| "Failed to create CGEventSource".to_string())?;

    const KEY_V: u16 = 9;
    const KEY_COMMAND: u16 = 55;

    let command_down = CGEvent::new_keyboard_event(source.clone(), KEY_COMMAND, true)
        .map_err(|_| "Failed to create key down event".to_string())?;
    command_down.set_flags(CGEventFlags::CGEventFlagCommand);

    let v_down = CGEvent::new_keyboard_event(source.clone(), KEY_V, true)
        .map_err(|_| "Failed to create key down event".to_string())?;
    v_down.set_flags(CGEventFlags::CGEventFlagCommand);

    let v_up = CGEvent::new_keyboard_event(source.clone(), KEY_V, false)
        .map_err(|_| "Failed to create key up event".to_string())?;
    v_up.set_flags(CGEventFlags::CGEventFlagCommand);

    let command_up = CGEvent::new_keyboard_event(source, KEY_COMMAND, false)
        .map_err(|_| "Failed to create key up event".to_string())?;

    let (snapshot, change_count) = unsafe {
        with_autorelease_pool(|| {
            let snapshot = capture_pasteboard();
            match write_pasteboard_text(text) {
                Some(change_count) => Ok((snapshot, change_count)),
                None => {
                    // Don't leave the clipboard cleared on a failed write.
                    restore_pasteboard(&snapshot);
                    Err("Failed to write to the clipboard".to_string())
                }
            }
        })
    }?;

    command_down.post(CGEventTapLocation::HID);
    v_down.post(CGEventTapLocation::HID);
    v_up.post(CGEventTapLocation::HID);
    command_up.post(CGEventTapLocation::HID);

    log::debug!(
        "[paste] (clipboard) cmd+v posted in {}ms",
        started.elapsed().as_millis()
    );
    Ok(PasteCleanup {
        snapshot,
        change_count,
    })
}

/// Put the previous pasteboard contents back after the target has read the
/// paste (call this a few hundred milliseconds after [`paste_text`]). Must run
/// on the main thread. Skips the restore if something else wrote to the
/// pasteboard in the meantime.
pub fn finish_paste(cleanup: PasteCleanup) {
    let started = std::time::Instant::now();
    unsafe {
        with_autorelease_pool(|| {
            if pasteboard_change_count() == cleanup.change_count {
                restore_pasteboard(&cleanup.snapshot);
                log::debug!(
                    "[paste] clipboard restored in {}ms",
                    started.elapsed().as_millis()
                );
            } else {
                log::debug!("[paste] clipboard changed after paste; not restoring");
            }
        })
    };
}
