//! Global hotkey runtime: configurable main shortcut plus a temporary Escape
//! registration while recording. The manager is created on the GPUI main
//! thread so the platform event loop (Win32 message loop / macOS Carbon hotkey
//! handler) dispatches its events. A forwarder thread translates hotkey ids
//! into app events.

use std::sync::{Arc, Mutex};

use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use gpui_kit::Keystroke;

use crate::state::{emit, AppEvent, EventTx};

pub const DEFAULT_SHORTCUT: &str = "F8";

#[derive(Default)]
struct HotkeyIds {
    main: Option<u32>,
    escape: Option<u32>,
}

pub struct HotkeyRuntime {
    manager: GlobalHotKeyManager,
    hotkey: HotKey,
    escape: Option<HotKey>,
    ids: Arc<Mutex<HotkeyIds>>,
}

impl HotkeyRuntime {
    pub fn new(shortcut: &str, tx: EventTx) -> Result<Self, String> {
        let manager = GlobalHotKeyManager::new()
            .map_err(|e| format!("Failed to create hotkey manager: {e}"))?;
        let hotkey = parse_shortcut(shortcut)?;
        manager
            .register(hotkey)
            .map_err(|e| format!("Failed to register shortcut '{shortcut}': {e}"))?;

        let ids = Arc::new(Mutex::new(HotkeyIds {
            main: Some(hotkey.id()),
            escape: None,
        }));

        let thread_ids = Arc::clone(&ids);
        std::thread::spawn(move || {
            let receiver = GlobalHotKeyEvent::receiver();
            while let Ok(event) = receiver.recv() {
                if event.state != HotKeyState::Pressed {
                    continue;
                }
                let ids = thread_ids.lock().unwrap();
                if Some(event.id) == ids.main {
                    emit(&tx, AppEvent::HotkeyToggle);
                } else if Some(event.id) == ids.escape {
                    emit(&tx, AppEvent::CancelRecording);
                }
            }
        });

        Ok(Self {
            manager,
            hotkey,
            escape: None,
            ids,
        })
    }

    pub fn change(&mut self, shortcut: &str) -> Result<(), String> {
        let new_hotkey = parse_shortcut(shortcut)?;
        if new_hotkey == self.hotkey {
            return Ok(());
        }
        self.manager
            .register(new_hotkey)
            .map_err(|e| format!("Failed to register shortcut '{shortcut}': {e}"))?;
        let _ = self.manager.unregister(self.hotkey);
        self.hotkey = new_hotkey;
        self.ids.lock().unwrap().main = Some(new_hotkey.id());
        log::info!("global hotkey changed to {shortcut}");
        Ok(())
    }

    pub fn register_escape(&mut self) -> Result<(), String> {
        if self.escape.is_some() {
            return Ok(());
        }
        let escape = HotKey::new(None, Code::Escape);
        self.manager
            .register(escape)
            .map_err(|e| format!("Failed to register Esc: {e}"))?;
        self.ids.lock().unwrap().escape = Some(escape.id());
        self.escape = Some(escape);
        Ok(())
    }

    pub fn unregister_escape(&mut self) {
        if let Some(escape) = self.escape.take() {
            let _ = self.manager.unregister(escape);
            self.ids.lock().unwrap().escape = None;
        }
    }
}

pub fn parse_shortcut(shortcut: &str) -> Result<HotKey, String> {
    let parts: Vec<&str> = shortcut
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        return Err("Empty shortcut".to_string());
    }

    let (modifier_parts, key_parts) = parts.split_at(parts.len() - 1);
    let mut modifiers = Modifiers::empty();
    for modifier in modifier_parts {
        match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= Modifiers::CONTROL,
            "alt" | "option" => modifiers |= Modifiers::ALT,
            "shift" => modifiers |= Modifiers::SHIFT,
            "super" | "meta" | "win" | "cmd" | "command" => modifiers |= Modifiers::SUPER,
            other => return Err(format!("Unknown modifier '{other}'")),
        }
    }

    let code = key_code(key_parts[0])?;
    Ok(HotKey::new(
        if modifiers.is_empty() {
            None
        } else {
            Some(modifiers)
        },
        code,
    ))
}

pub fn format_shortcut(shortcut: &str) -> String {
    shortcut.split('+').collect::<Vec<_>>().join(" + ")
}

/// Convert a GPUI key-down keystroke into the canonical shortcut string used by
/// the config and `parse_shortcut`. Modifier-only presses return `Ok(None)` so
/// the settings view can keep listening.
pub fn keystroke_to_shortcut(keystroke: &Keystroke) -> Result<Option<String>, String> {
    let key = keystroke.key.as_str();
    if is_modifier_key(key) {
        return Ok(None);
    }

    let key_name =
        canonical_key_name(key).ok_or_else(|| format!("Unsupported shortcut key '{key}'"))?;
    let mut parts = Vec::new();
    if keystroke.modifiers.control {
        parts.push("Ctrl".to_string());
    }
    if keystroke.modifiers.alt {
        parts.push("Alt".to_string());
    }
    if keystroke.modifiers.shift {
        parts.push("Shift".to_string());
    }
    if keystroke.modifiers.platform {
        parts.push("Super".to_string());
    }
    parts.push(key_name);
    Ok(Some(parts.join("+")))
}

fn is_modifier_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "control"
            | "ctrl"
            | "alt"
            | "shift"
            | "platform"
            | "cmd"
            | "command"
            | "super"
            | "fn"
            | "meta"
    )
}

fn canonical_key_name(key: &str) -> Option<String> {
    let lower = key.to_ascii_lowercase();
    if lower.len() == 1 {
        let ch = lower.chars().next().unwrap();
        if ch.is_ascii_alphabetic() {
            return Some(ch.to_ascii_uppercase().to_string());
        }
        if ch.is_ascii_digit() {
            return Some(ch.to_string());
        }
    }
    if let Some(number) = lower.strip_prefix('f') {
        if let Ok(n) = number.parse::<u8>() {
            if (1..=24).contains(&n) {
                return Some(format!("F{n}"));
            }
        }
    }
    let named = match lower.as_str() {
        "space" => "Space",
        "enter" => "Enter",
        "tab" => "Tab",
        "escape" => "Escape",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "insert" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "menu" => "Menu",
        "`" | "-" | "=" | "[" | "]" | "\\" | ";" | "'" | "," | "." | "/" => {
            return Some(key.to_string())
        }
        _ => return None,
    };
    Some(named.to_string())
}

fn key_code(name: &str) -> Result<Code, String> {
    let lower = name.to_ascii_lowercase();
    if lower.len() == 1 {
        let ch = lower.chars().next().unwrap();
        if let Some(code) = letter_code(ch) {
            return Ok(code);
        }
        if let Some(code) = digit_code(ch) {
            return Ok(code);
        }
    }
    if let Some(number) = lower.strip_prefix('f') {
        if let Ok(n) = number.parse::<u8>() {
            if let Some(code) = function_code(n) {
                return Ok(code);
            }
        }
    }
    let code = match lower.as_str() {
        "space" => Code::Space,
        "enter" | "return" => Code::Enter,
        "tab" => Code::Tab,
        "escape" | "esc" => Code::Escape,
        "backspace" => Code::Backspace,
        "delete" | "del" => Code::Delete,
        "insert" | "ins" => Code::Insert,
        "home" => Code::Home,
        "end" => Code::End,
        "pageup" | "pgup" => Code::PageUp,
        "pagedown" | "pgdn" => Code::PageDown,
        "up" | "arrowup" => Code::ArrowUp,
        "down" | "arrowdown" => Code::ArrowDown,
        "left" | "arrowleft" => Code::ArrowLeft,
        "right" | "arrowright" => Code::ArrowRight,
        "menu" | "apps" => Code::ContextMenu,
        "`" | "backquote" => Code::Backquote,
        "-" | "minus" => Code::Minus,
        "=" | "equal" => Code::Equal,
        "[" | "bracketleft" => Code::BracketLeft,
        "]" | "bracketright" => Code::BracketRight,
        "\\" | "backslash" => Code::Backslash,
        ";" | "semicolon" => Code::Semicolon,
        "'" | "quote" => Code::Quote,
        "," | "comma" => Code::Comma,
        "." | "period" => Code::Period,
        "/" | "slash" => Code::Slash,
        "num0" | "numpad0" => Code::Numpad0,
        "num1" | "numpad1" => Code::Numpad1,
        "num2" | "numpad2" => Code::Numpad2,
        "num3" | "numpad3" => Code::Numpad3,
        "num4" | "numpad4" => Code::Numpad4,
        "num5" | "numpad5" => Code::Numpad5,
        "num6" | "numpad6" => Code::Numpad6,
        "num7" | "numpad7" => Code::Numpad7,
        "num8" | "numpad8" => Code::Numpad8,
        "num9" | "numpad9" => Code::Numpad9,
        other => return Err(format!("Unsupported key '{other}'")),
    };
    Ok(code)
}

fn letter_code(ch: char) -> Option<Code> {
    Some(match ch {
        'a' => Code::KeyA,
        'b' => Code::KeyB,
        'c' => Code::KeyC,
        'd' => Code::KeyD,
        'e' => Code::KeyE,
        'f' => Code::KeyF,
        'g' => Code::KeyG,
        'h' => Code::KeyH,
        'i' => Code::KeyI,
        'j' => Code::KeyJ,
        'k' => Code::KeyK,
        'l' => Code::KeyL,
        'm' => Code::KeyM,
        'n' => Code::KeyN,
        'o' => Code::KeyO,
        'p' => Code::KeyP,
        'q' => Code::KeyQ,
        'r' => Code::KeyR,
        's' => Code::KeyS,
        't' => Code::KeyT,
        'u' => Code::KeyU,
        'v' => Code::KeyV,
        'w' => Code::KeyW,
        'x' => Code::KeyX,
        'y' => Code::KeyY,
        'z' => Code::KeyZ,
        _ => return None,
    })
}

fn digit_code(ch: char) -> Option<Code> {
    Some(match ch {
        '0' => Code::Digit0,
        '1' => Code::Digit1,
        '2' => Code::Digit2,
        '3' => Code::Digit3,
        '4' => Code::Digit4,
        '5' => Code::Digit5,
        '6' => Code::Digit6,
        '7' => Code::Digit7,
        '8' => Code::Digit8,
        '9' => Code::Digit9,
        _ => return None,
    })
}

fn function_code(n: u8) -> Option<Code> {
    Some(match n {
        1 => Code::F1,
        2 => Code::F2,
        3 => Code::F3,
        4 => Code::F4,
        5 => Code::F5,
        6 => Code::F6,
        7 => Code::F7,
        8 => Code::F8,
        9 => Code::F9,
        10 => Code::F10,
        11 => Code::F11,
        12 => Code::F12,
        13 => Code::F13,
        14 => Code::F14,
        15 => Code::F15,
        16 => Code::F16,
        17 => Code::F17,
        18 => Code::F18,
        19 => Code::F19,
        20 => Code::F20,
        21 => Code::F21,
        22 => Code::F22,
        23 => Code::F23,
        24 => Code::F24,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Keystroke, Modifiers as GpuiModifiers};

    #[test]
    fn parses_bare_function_key() {
        let hotkey = parse_shortcut("F8").unwrap();
        assert_eq!(hotkey.key, Code::F8);
        assert_eq!(hotkey.mods, Modifiers::empty());
    }

    #[test]
    fn parses_modifier_chords() {
        let hotkey = parse_shortcut("Ctrl+Shift+K").unwrap();
        assert_eq!(hotkey.key, Code::KeyK);
        assert_eq!(hotkey.mods, Modifiers::CONTROL | Modifiers::SHIFT);

        let hotkey = parse_shortcut("Alt+Space").unwrap();
        assert_eq!(hotkey.key, Code::Space);
        assert_eq!(hotkey.mods, Modifiers::ALT);
    }

    #[test]
    fn rejects_unknown_keys_and_modifiers() {
        assert!(parse_shortcut("Hyper+Q").is_err());
        assert!(parse_shortcut("Ctrl+Frobnicate").is_err());
        assert!(parse_shortcut("").is_err());
    }

    #[test]
    fn formats_for_display() {
        assert_eq!(format_shortcut("Ctrl+Shift+K"), "Ctrl + Shift + K");
    }

    #[test]
    fn converts_gpui_keystrokes() {
        let keystroke = Keystroke {
            modifiers: GpuiModifiers {
                control: true,
                shift: true,
                ..Default::default()
            },
            key: "k".into(),
            key_char: Some("k".into()),
        };
        assert_eq!(
            keystroke_to_shortcut(&keystroke).unwrap().as_deref(),
            Some("Ctrl+Shift+K")
        );

        let keystroke = Keystroke {
            modifiers: GpuiModifiers::default(),
            key: "f8".into(),
            key_char: None,
        };
        assert_eq!(
            keystroke_to_shortcut(&keystroke).unwrap().as_deref(),
            Some("F8")
        );

        let modifier_only = Keystroke {
            modifiers: GpuiModifiers {
                control: true,
                ..Default::default()
            },
            key: "control".into(),
            key_char: None,
        };
        assert_eq!(keystroke_to_shortcut(&modifier_only).unwrap(), None);
    }
}
