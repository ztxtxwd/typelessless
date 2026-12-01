//! Recording HUD, ported from the Tauri/HTML recorder overlay: a 34 px pill
//! with a cancel button, a live 10-bar waveform and a confirm button; while the
//! audio device is starting it shows three pulsing dots, and while waiting for
//! the transcription it shows a shimmering "Thinking" label with a progress
//! fill.
//!
//! The window is 240×160 logical px so the pill's drop shadow has room (GPUI
//! expands a shadow by 3× blur radius plus spread), and it sits bottom-center
//! on the monitor under the cursor, 5% of the monitor height above the bottom
//! edge.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::{box_shadow, shimmer::ShimmerText, Icon};
use gpui_kit::{
    div, px, rgba, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Task,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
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
    GetClientRect, GetCursorPos, GetWindowLongPtrW, GetWindowRect, SetWindowLongPtrW, SetWindowPos,
    ShowWindowAsync, GWL_EXSTYLE, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use crate::state::{emit, AppEvent, EventTx};

// GPUI expands a drop shadow by `blur_radius * 3 + spread` (18*3 + 2 = 56 px
// here), so the window must keep at least that much padding around the pill.
const WINDOW_WIDTH: f32 = 240.0;
const WINDOW_HEIGHT: f32 = 160.0;
const PILL_WIDTH: f32 = 114.0;
const PILL_HEIGHT: f32 = 34.0;
// The Tauri recorder window was 90 px tall with the pill centered; keep the
// pill at the same visual height now that the window is taller for the shadow.
const REFERENCE_WINDOW_HEIGHT: f32 = 90.0;

const BAR_COUNT: usize = 10;
const BAR_WIDTH: f32 = 2.0;
const BAR_GAP: f32 = 2.0;
const WAVEFORM_WIDTH: f32 = 38.0;
const WAVEFORM_HEIGHT: f32 = 22.0;

const PILL_BG: u32 = 0x1414_16F2;
const PILL_BORDER: u32 = 0xFFFF_FF14;
const PILL_SHADOW: u32 = 0x0000_0073;

const BUTTON_BG: u32 = 0xFFFF_FF14;
const BUTTON_BG_HOVER: u32 = 0xFFFF_FF29;
const BUTTON_FG: u32 = 0xFFFF_FFD9;
const CONFIRM_BG: u32 = 0xFFFF_FFFF;
const CONFIRM_BG_HOVER: u32 = 0xFFFF_FFE0;
const CONFIRM_FG: u32 = 0x1111_11FF;
const WAVEFORM_BAR: u32 = 0xFFFF_FFFF;
const PROGRESS_BG: u32 = 0xFFFF_FF1F;
const THINKING_BASE: u32 = 0xFFFF_FF59;
const LOADING_DOT: u32 = 0xFFFF_FFD9;

const BAR_FREQ: [f32; BAR_COUNT] = [2.1, 3.4, 1.8, 2.9, 3.7, 2.3, 3.1, 1.6, 2.7, 3.9];
const BAR_PHASE: [f32; BAR_COUNT] = [0.3, 2.1, 4.2, 1.2, 5.3, 3.6, 0.9, 2.8, 4.8, 1.9];
const BAR_BIAS: [f32; BAR_COUNT] = [0.6, 0.85, 0.5, 0.95, 0.7, 1.0, 0.55, 0.8, 0.65, 0.9];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudState {
    Hidden,
    Loading,
    Recording,
    Processing,
}

pub struct HudView {
    state: HudState,
    hwnd: isize,
    scale_factor: f32,
    tx: EventTx,
    level: Option<Arc<AtomicU32>>,
    displayed_level: f32,
    started_at: Instant,
    loading_started: Instant,
    loading_phase: f32,
    progress_started: Instant,
    progress: f32,
    bar_heights: [f32; BAR_COUNT],
    anim_task: Option<Task<()>>,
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
    data: *mut std::ffi::c_void,
    size: usize,
}

type SetWindowCompositionAttributeFn =
    unsafe extern "system" fn(HWND, *mut WindowCompositionAttributeData) -> i32;

/// Open the HUD window hidden.
pub fn open_window(cx: &mut App, tx: EventTx) -> anyhow::Result<Entity<HudView>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(gpui_kit::Bounds::new(
            gpui_kit::point(px(0.), px(0.)),
            gpui_kit::size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT)),
        ))),
        titlebar: None,
        focus: false,
        show: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..WindowOptions::default()
    };

    let built = std::rc::Rc::new(std::cell::RefCell::new(None));
    let built_slot = built.clone();
    cx.open_window(options, move |window, cx| {
        let hwnd = raw_hwnd(window).unwrap_or(0);
        log::debug!("hud hwnd={hwnd}");
        if hwnd != 0 {
            unsafe { configure_window(hwnd) };
        }
        let scale_factor = window.scale_factor();
        log::debug!(
            "hud window created: bounds={:?} visibility={:?}",
            window.bounds(),
            window.visibility()
        );
        // Deliberately not wrapped in gpui_base::Root: the component Root
        // plugin paints the theme's window background, which is opaque and
        // would show around the pill's transparent margins.
        let view = cx.new(|_| HudView {
            state: HudState::Hidden,
            hwnd,
            scale_factor,
            tx,
            level: None,
            displayed_level: 0.0,
            started_at: Instant::now(),
            loading_started: Instant::now(),
            loading_phase: 0.0,
            progress_started: Instant::now(),
            progress: 0.0,
            bar_heights: [2.0; BAR_COUNT],
            anim_task: None,
        });
        *built_slot.borrow_mut() = Some(view.clone());
        view
    })?;
    let view = built
        .borrow_mut()
        .take()
        .expect("hud window built its view");
    Ok(view)
}

impl HudView {
    pub fn show_loading(&mut self, cx: &mut Context<Self>) {
        self.state = HudState::Loading;
        self.level = None;
        self.loading_started = Instant::now();
        self.loading_phase = 0.0;
        self.show_window();
        self.ensure_animation(cx);
        cx.notify();
    }

    pub fn begin_recording(&mut self, level: Arc<AtomicU32>, cx: &mut Context<Self>) {
        self.state = HudState::Recording;
        self.level = Some(level);
        self.displayed_level = 0.0;
        self.started_at = Instant::now();
        self.progress = 0.0;
        self.bar_heights = [2.0; BAR_COUNT];
        self.show_window();
        self.ensure_animation(cx);
        cx.notify();
    }

    pub fn show_processing(&mut self, cx: &mut Context<Self>) {
        if self.state != HudState::Processing {
            self.state = HudState::Processing;
            self.level = None;
            self.progress_started = Instant::now();
            self.progress = 0.0;
        }
        self.show_window();
        self.ensure_animation(cx);
        cx.notify();
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        if self.state == HudState::Hidden {
            return;
        }
        self.state = HudState::Hidden;
        self.level = None;
        self.anim_task = None;
        self.hide_window();
        cx.notify();
    }

    fn show_window(&self) {
        let hwnd = self.hwnd;
        let scale = self.scale_factor;
        if hwnd != 0 {
            std::thread::spawn(move || unsafe {
                show_window_under_cursor(hwnd, scale);
            });
        }
    }

    fn hide_window(&self) {
        let hwnd = self.hwnd;
        if hwnd != 0 {
            std::thread::spawn(move || unsafe {
                ShowWindowAsync(hwnd as HWND, SW_HIDE);
            });
        }
    }

    fn ensure_animation(&mut self, cx: &mut Context<Self>) {
        if self.anim_task.is_some() {
            return;
        }
        self.anim_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let keep = this
                .update(cx, |this, cx| {
                    if this.state == HudState::Hidden {
                        return false;
                    }
                    this.tick();
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
        }));
    }

    fn tick(&mut self) {
        match self.state {
            HudState::Loading => {
                self.loading_phase = self.loading_started.elapsed().as_secs_f32();
            }
            HudState::Recording => {
                let target = self
                    .level
                    .as_ref()
                    .map(|level| {
                        let rms = f32::from_bits(level.load(Ordering::Relaxed));
                        (rms.sqrt() * 4.0).min(1.0)
                    })
                    .unwrap_or(0.0)
                    .max(0.15);
                self.displayed_level += (target - self.displayed_level) * 0.25;

                let t = self.started_at.elapsed().as_secs_f32();
                let max_bar_height = WAVEFORM_HEIGHT * 0.9;
                for (ix, height) in self.bar_heights.iter_mut().enumerate() {
                    let wobble = 0.55
                        + 0.45
                            * (0.6 * (t * BAR_FREQ[ix] + BAR_PHASE[ix]).sin()
                                + 0.4 * (t * BAR_FREQ[ix] * 0.53 + BAR_PHASE[ix] * 1.7).sin());
                    *height =
                        (BAR_BIAS[ix] * wobble * self.displayed_level * max_bar_height).max(2.0);
                }
            }
            HudState::Processing => {
                // @keyframes progress-fill: 0→80% in 1 s, 80→90% by 1.6 s,
                // then a slow crawl to 98% at 8 s.
                let elapsed = self.progress_started.elapsed().as_secs_f32();
                self.progress = if elapsed < 1.0 {
                    elapsed * 0.8
                } else if elapsed < 1.6 {
                    0.8 + (elapsed - 1.0) / 0.6 * 0.1
                } else if elapsed < 8.0 {
                    0.9 + (elapsed - 1.6) / 6.4 * 0.08
                } else {
                    0.98
                };
            }
            HudState::Hidden => {}
        }
    }

    fn render_pill(&self, loading: bool, recording: bool, processing: bool) -> impl IntoElement {
        let tx = self.tx.clone();

        let mut cancel = div()
            .id("hud-cancel")
            .flex()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded_full()
            .bg(rgba(BUTTON_BG))
            .hover(|style| style.bg(rgba(BUTTON_BG_HOVER)))
            .cursor_pointer()
            .child(
                Icon::new(IconName::Close)
                    .size(px(11.))
                    .text_color(rgba(BUTTON_FG)),
            );
        if recording {
            cancel = cancel.on_click(move |_, _, _| {
                emit(&tx, AppEvent::CancelRecording);
            });
        } else {
            cancel = cancel.opacity(0.0);
        }

        let tx = self.tx.clone();
        let mut confirm = div()
            .id("hud-confirm")
            .flex()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded_full()
            .bg(rgba(CONFIRM_BG))
            .hover(|style| style.bg(rgba(CONFIRM_BG_HOVER)))
            .cursor_pointer()
            .child(
                Icon::new(IconName::Check)
                    .size(px(12.))
                    .text_color(rgba(CONFIRM_FG)),
            );
        if recording {
            confirm = confirm.on_click(move |_, _, _| {
                emit(&tx, AppEvent::ConfirmRecording);
            });
        } else {
            confirm = confirm.opacity(0.0);
        }

        let mut center = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .w(px(WAVEFORM_WIDTH))
            .h(px(WAVEFORM_HEIGHT));
        if loading {
            center = center.gap(px(4.)).children((0..3).map(|ix| {
                let phase = (self.loading_phase + ix as f32 * 0.15) % 1.0;
                let bounce = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
                let size = 4.0 * (0.85 + 0.30 * bounce);
                let opacity = 0.3 + 0.7 * bounce;
                div()
                    .size(px(size))
                    .rounded_full()
                    .bg(rgba(LOADING_DOT))
                    .opacity(opacity)
            }));
        } else if !processing {
            center = center
                .gap(px(BAR_GAP))
                .children(self.bar_heights.iter().map(|height| {
                    div()
                        .w(px(BAR_WIDTH))
                        .h(px(*height))
                        .rounded_full()
                        .bg(rgba(WAVEFORM_BAR))
                }));
        }

        let mut pill = div()
            .relative()
            .size_full()
            .rounded_full()
            .bg(rgba(PILL_BG))
            .border_1()
            .border_color(rgba(PILL_BORDER))
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .px(px(4.))
            .gap(px(8.));

        if processing {
            pill = pill.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(PILL_WIDTH * self.progress))
                    .bg(rgba(PROGRESS_BG)),
            );
        }

        pill = pill.child(cancel).child(center).child(confirm);

        if processing {
            pill = pill.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        ShimmerText::new("Thinking")
                            .id("hud-thinking")
                            .duration(Duration::from_millis(1600))
                            .highlight_color(rgba(0xFFFF_FFFF))
                            .text_color(rgba(THINKING_BASE))
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            );
        }

        div()
            .w(px(PILL_WIDTH))
            .h(px(PILL_HEIGHT))
            .rounded_full()
            .shadow(vec![box_shadow(0., 0., 18., 2., rgba(PILL_SHADOW).into())])
            .child(pill)
    }
}

impl Render for HudView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let loading = self.state == HudState::Loading;
        let recording = self.state == HudState::Recording;
        let processing = self.state == HudState::Processing;
        let pill = self.render_pill(loading, recording, processing);

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(pill)
    }
}

pub(crate) fn raw_hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// The HUD accepts mouse input for its buttons, but must never take focus.
unsafe fn configure_window(hwnd: isize) {
    let hwnd = hwnd as HWND;
    let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    SetWindowLongPtrW(
        hwnd,
        GWL_EXSTYLE,
        ex_style | WS_EX_NOACTIVATE as isize | WS_EX_TOOLWINDOW as isize,
    );
    disable_dwm_background(hwnd);

    // GPUI asks DWM for an "accent" transparent background. On Windows 11 that
    // can render as a translucent white card behind the window content, which
    // would show around the pill. Turn the accent off so the DirectComposition
    // surface composites with true per-pixel alpha.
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

unsafe fn show_window_under_cursor(hwnd: isize, scale: f32) {
    const MONITOR_DEFAULTTONEAREST_FLAG: u32 = MONITOR_DEFAULTTONEAREST;
    let hwnd = hwnd as HWND;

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

    let content_width = (WINDOW_WIDTH * scale).round() as i32;
    let content_height = (WINDOW_HEIGHT * scale).round() as i32;
    let bottom_margin = (monitor_height as f32 * 0.05).round() as i32;

    let x = work.left + (monitor_width - content_width) / 2;
    let y = work.top + monitor_height
        - bottom_margin
        - (REFERENCE_WINDOW_HEIGHT * scale / 2.0).round() as i32
        - content_height / 2;

    // GPUI windows carry an invisible resize frame; size the outer window so
    // the client area is exactly the requested 240×160 logical rectangle, and
    // remember the exact (possibly asymmetric) frame insets.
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
