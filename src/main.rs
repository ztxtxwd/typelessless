// Hide console window on release builds (still shows in debug for logging).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod audio;
mod config;
mod dictation;
mod hotkey;
mod hud;
mod platform;
mod settings;
mod state;
mod stt;
mod tray;

use gpui_kit::{App, AppContext as _};

use crate::config::AppConfig;
use crate::dictation::{Dictation, DictationHandle};

fn main() {
    config::ensure_dirs();
    init_logging();
    install_panic_hook();
    log::info!("--- typelessless starting ---");

    let config = config::load_config();

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // Build the app after the launch callback returns: creating and
            // activating windows inside `Application::run`'s own App borrow
            // drops their move/resize events and leaves them hidden.
            cx.spawn(async move |cx| {
                let result = cx.update(|cx| launch(cx, config));
                if let Err(error) = result {
                    log::error!("startup failed: {error:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}

fn launch(cx: &mut App, config: AppConfig) -> anyhow::Result<()> {
    platform::setup_app(cx);
    if !platform::ensure_accessibility_permission() {
        log::warn!("accessibility permission not granted — text injection may fail");
    }

    let (tx, rx) = state::channel();

    // The tray icon and the global hotkey each own a native event source
    // created on this thread, so GPUI's event loop dispatches their events.
    let tray = tray::build(tx.clone())?;
    let (hotkey, startup_error) = match hotkey::HotkeyRuntime::new(&config.shortcut, tx.clone()) {
        Ok(hotkey) => (Some(hotkey), None),
        Err(error) => {
            log::error!("{error}");
            (None, Some(error))
        }
    };

    let hud = hud::open_window(cx, tx.clone())?;
    let model = cx.new(|cx| Dictation::new(cx, config.clone(), rx, tx.clone(), hud, tray, hotkey));
    cx.set_global(DictationHandle::new(model.clone()));

    // The Tauri build opens Settings on first launch when no API key is set.
    // A shortcut that could not register is surfaced in the same window.
    if config.api_key.trim().is_empty() {
        model.update(cx, |model, cx| {
            model.open_settings(startup_error.clone(), cx)
        });
    } else if let Some(error) = startup_error {
        model.update(cx, |model, cx| model.open_settings(Some(error), cx));
    }

    log::info!("typelessless ready — {} to start/stop", config.shortcut);
    Ok(())
}

/// Debug builds log to stderr. Release builds have no console, so logs go to
/// `<config dir>/typelessless.log` instead — otherwise a silent startup failure
/// is undiagnosable.
fn init_logging() {
    let mut builder = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("typelessless=debug,gpui=warn,info"),
    );

    #[cfg(not(debug_assertions))]
    if let Some(path) = release_log_path() {
        if let Ok(file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            builder.target(env_logger::Target::Pipe(Box::new(file)));
        }
    }

    builder.init();
}

#[cfg(not(debug_assertions))]
fn release_log_path() -> Option<std::path::PathBuf> {
    Some(config::config_dir().join("typelessless.log"))
}

fn panic_log_path() -> std::path::PathBuf {
    #[cfg(not(debug_assertions))]
    {
        config::config_dir().join("typelessless.log")
    }
    #[cfg(debug_assertions)]
    {
        std::env::current_dir()
            .unwrap_or_default()
            .join("typelessless-diag.log")
    }
}

/// Mirror panics to a file. GPUI callback panics otherwise only reach the
/// console, which release builds hide.
fn install_panic_hook() {
    let path = panic_log_path();

    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write;

        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|value| value.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<non-string>".to_string());
        let line = format!(
            "[panic] thread={:?} location={:?} payload={payload}",
            std::thread::current().name(),
            info.location(),
        );

        eprintln!("{line}");
        let _ = std::io::stderr().flush();
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let _ = writeln!(file, "{line}");
        }
    }));
}
