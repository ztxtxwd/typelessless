//! Platform glue: HUD window presentation, settings-window activation,
//! foreground focus capture/restore, and text injection.
//!
//! Windows uses Win32 window styles / DWM / DirectComposition plus Unicode key
//! injection. macOS uses AppKit panels, NSWorkspace focus restore and CGEvent
//! Unicode injection. Audio, transcription and config are platform-neutral.

/// Logical geometry of the recording HUD, passed to the platform presenter.
#[derive(Clone, Copy)]
pub struct HudGeometry {
    pub width: f32,
    pub height: f32,
    /// Height of the original 220×90 Tauri window; keeps the pill at the same
    /// visual height inside the taller shadow-padded window.
    pub reference_height: f32,
    /// Windows scales logical px by this; macOS sizes in points and ignores it.
    #[allow(dead_code)]
    pub scale_factor: f32,
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(not(any(windows, target_os = "macos")))]
compile_error!("typelessless currently supports Windows and macOS only");
