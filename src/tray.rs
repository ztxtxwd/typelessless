//! Tray icon: Settings / Quit. The tray is created on the GPUI main thread so
//! the platform's event loop dispatches menu events (Win32 window on Windows,
//! NSStatusItem on macOS). The icon value must stay alive for the whole process.

use anyhow::{anyhow, Context, Result};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem},
    Icon, TrayIcon, TrayIconBuilder,
};

use crate::state::{emit, AppEvent, EventTx};

pub fn build(tx: EventTx) -> Result<TrayIcon> {
    let menu = Menu::new();
    let settings_item = MenuItem::new("设置…", true, None);
    let quit_item = MenuItem::new("退出", true, None);
    let settings_id = settings_item.id().clone();
    let quit_id = quit_item.id().clone();
    menu.append(&settings_item).context("append settings")?;
    menu.append(&quit_item).context("append quit")?;

    // The macOS menu bar needs a monochrome template image: AppKit tints it
    // white on a dark menu bar and black on a light one. The Windows tray
    // keeps the coloured app icon.
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(true)
        .with_tooltip("Typelessless")
        .with_icon(load_icon()?)
        .with_icon_as_template(cfg!(target_os = "macos"))
        .build()
        .context("build tray")?;

    std::thread::spawn(move || {
        let receiver = MenuEvent::receiver();
        while let Ok(event) = receiver.recv() {
            if event.id == settings_id {
                emit(&tx, AppEvent::OpenSettings);
            } else if event.id == quit_id {
                emit(&tx, AppEvent::Quit);
            }
        }
    });

    Ok(tray)
}

fn load_icon() -> Result<Icon> {
    // The macOS asset is a transparent, monochrome glyph used as a template
    // image. The Windows tray icon is the black rounded-square app mark.
    #[cfg(target_os = "macos")]
    let bytes: &[u8] = include_bytes!("../assets/tray-icon-template.png");
    #[cfg(not(target_os = "macos"))]
    let bytes: &[u8] = include_bytes!("../assets/tray-icon.png");
    let image = image::load_from_memory(bytes).context("decode tray icon")?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    Icon::from_rgba(rgba.into_raw(), width, height)
        .map_err(|error| anyhow!("invalid tray icon: {error:?}"))
}
