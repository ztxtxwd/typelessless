# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with
this repository.

This project is **Typelessless**, a fork of
[Light Whisper](https://github.com/aluzed/light-whisper) (MIT). It has been
migrated from Tauri v2 + vanilla JS to **GPUI Kit**. The original Tauri app is
preserved in git history under the `tauri-final` tag; it is not built by this
crate.

## Build & Run

```powershell
cargo run --release
cargo check
cargo clippy
```

macOS runtime tests need the `.app` bundle (microphone TCC permission comes from
its Info.plist): `bash packaging/macos/bundle.sh && open dist/Typelessless.app`.
The bundle also sets `LSUIElement`, matching the accessory activation policy.

- Toolchain: `rust-toolchain.toml` pins Rust `1.100.1` (GPUI Kit's `gpui-pre`
  uses a newer standard-library API).
- Windows and macOS are supported. Windows uses Win32 composition/DWM and
  `AttachThreadInput`; macOS uses AppKit, NSWorkspace, CGEvent and the
  Accessibility permission. Linux is not supported.
- Release builds have no console on Windows; logs go to
  `<config dir>\typelessless.log`, debug to stderr.

## Architecture

```
src/main.rs        GPUI application bootstrap; tray + hotkey on the main thread;
                   settings auto-open when api_key is empty; logging/panic hook.
src/dictation.rs   Dictation entity (GPUI `Global` strong handle lives here).
                   Owns the state machine, AudioRecorder, DoubaoEngine, hotkey
                   runtime, tray icon, HUD entity, settings window handle and the
                   async event loop.
src/state.rs       AppEvent + async-channel; all worker threads report events.
src/config.rs      AppConfig JSON at ~/typelessless/config.json (TYPELESSLESS_CONFIG_DIR overrides).
src/audio.rs       AudioRecorder: cpal stream on a dedicated thread, device by
                   name, start() blocks until capture confirmed (3s timeout),
                   publishes RMS for the HUD, f32 samples, resample helper.
src/stt.rs         DoubaoEngine (blocking reqwest): ARK Responses API, base64
                   WAV data URL, DEFAULT_SYSTEM_PROMPT, report_no_speech tool.
src/platform/      OS glue. mod.rs defines HudGeometry; windows.rs has Win32
                   HUD/settings/focus/enigo; macos.rs has AppKit NSPanel,
                   NSWorkspace focus, clipboard/Cmd+V paste and AX permission.
src/hotkey.rs      HotkeyRuntime: configurable main shortcut + temporary Escape
                   registration while recording; shortcut string parser.
src/hud.rs         GPUI pill HUD: loading dots / waveform / Thinking + progress.
src/settings.rs    GPUI Kit settings: device, key, model, language, system
                   prompt, shortcut assign/default, save.
src/tray.rs        tray-icon menu (Settings/Quit); macOS uses the transparent
                   template PNG, Windows the black app icon.
```

## Data flow

```
F8 (or configured shortcut)
  → Dictation::start_recording (capture foreground PID via platform)
  → HUD loading; AudioRecorder::start on worker thread (blocks until capture)
  → RecordingStarted → HUD waveform; Esc registered
F8 again / ✓
  → stop recorder on worker thread → RecordingStopped { f32 samples, rate }
  → RMS silence check → resample 16k → DoubaoEngine::transcribe (worker thread)
  → TranscriptionDone → HUD hidden
  → platform::activate_pid(previous) → 200ms → platform::paste_text
Esc / ✕
  → discard the take, restore focus, hide HUD
```

## Key constraints

- **cpal::Stream is not Send**: it lives on the recording thread. Only Arc-wrapped
  state crosses threads; `AudioRecorder` has `unsafe impl Send/Sync` for that.
- **Start is blocking**: the worker thread calls `AudioRecorder::start`; the UI
  thread must never block on it. The HUD's loading state covers the wait.
- **Silence threshold**: raw f32 RMS < `1e-6` aborts with a "No audio detected"
  error. The model's `report_no_speech` tool returns an empty string instead of
  text; empty results are not pasted.
- **Focus restore**: capture the foreground PID before starting;
  `platform::activate_pid` restores it before injection (Win32
  `AttachThreadInput` / NSRunningApplication). Do not call `Window::set_focus`
  on the HUD/settings during recording.
- **HUD transparency (Windows)**: open the HUD window with `cx.open_window`, NOT
  `gpui_kit::open_window` — the component `Root` plugin paints the theme window
  background (opaque) behind the pill. The window also disables DWM chrome and
  the Win11 accent policy; keep those calls if restructuring the HUD.
- **HUD (macOS)**: GPUI's `WindowKind::PopUp` is already a non-activating NSPanel
  at popup level with `CanJoinAllSpaces | FullScreenAuxiliary`. The platform
  layer only sets `setHidesOnDeactivate:NO` (the app is an accessory) and
  `setHasShadow:NO` (the pill paints its own). Do not lower the level or replace
  GPUI's collection behavior.
- **Platform split**: all OS-specific code is in `src/platform/`. Windows HUD
  work is dispatched to helper threads because Win32 calls re-enter the GPUI App
  borrow; macOS AppKit calls must stay on the main thread. The HUD presents from
  the foreground executor after the entity update returns, because AppKit posts
  window notifications synchronously from `orderFront`/`setFrame` and the GPUI
  move handler would re-enter a borrowed App.
- **HUD frame constraint (macOS)**: AppKit clamps a window frame to
  `NSScreen.visibleFrame` when it is ordered on screen, but not on `setFrame` of
  a visible window. The 160 px shadow window reaches into the Dock, so
  `present_hud` re-applies the target frame after `orderFrontRegardless`; without
  that second call the HUD appears higher and drops on the next state update.
- **Activation policy (macOS)**: `platform::setup_app` sets
  `ActivationPolicy::Accessory` so the app lives in the menu bar with no Dock
  icon; the settings window still opens normally.
- **Accessibility (macOS)**: `platform::ensure_accessibility_permission` prompts
  for AX trust at startup; `paste_text` fails loudly without it. TCC matches the
  ad-hoc signature's cdhash, so every local rebuild invalidates the grant:
  remove and re-add the app in Privacy & Security → Accessibility, or run
  `tccutil reset Accessibility com.typelessless.desktop` and relaunch. A
  Developer ID signature would keep the grant stable across builds.
- **HUD shadow padding**: GPUI expands shadows by `3 × blur_radius + spread`
  (18×3 + 2 = 56 px). The 114×34 pill sits in a 240×160 window (63 px padding);
  shrinking the window clips the shadow.
- **HUD click-through is intentionally not enabled**: ✕/✓ must be clickable;
  the window is `WS_EX_NOACTIVATE` so clicking never steals focus.
- **No `Root` for the HUD**: `Icon`/`ShimmerText` need only the theme globals.
- **Settings errors**: `Dictation::show_error` opens/activates the settings
  window and pushes a gpui-component notification; the settings footer also
  shows the message.
- **Shortcut changes**: Settings "Assign"/"Default" call
  `Dictation::change_shortcut`, which registers the new hotkey first (an invalid
  or conflicting shortcut keeps the old one), saves `config.json`, and updates
  the display. The Escape hotkey is registered only while recording.
- **Config is JSON**, not TOML: `audio_device`, `language`, `shortcut`,
  `api_key`, `model`, `system_prompt`. The Tauri build's file lives at
  `~/typelessless/config.json` and is read by the GPUI app too.
- **Paste path**: Windows uses `enigo.text` (SendInput `KEYEVENTF_UNICODE`).
  macOS writes the text to the general pasteboard, then presses the target
  app's Edit → Paste menu item through the Accessibility API (found by its
  Command+V key equivalent, preferring a localized "Paste" title). A synthetic
  Cmd+V is only the fallback; it is posted with `CGEventPostToPid` (never the
  HID tap) and a private event source, so other apps and global hotkeys never
  see it. The dictation flow waits until physical modifiers are released
  before pasting, because macOS merges held modifiers into synthetic events
  and a leftover Option/Control turns Cmd+V into a different app shortcut.
  The previous pasteboard contents are restored by `finish_paste` after an
  800 ms background timer (skipping the restore if the change count moved).
  Chromium/Electron ignores a Unicode string on synthetic key events — Apple
  documents that frameworks may derive text from the virtual keycode instead
  — so `CGEvent::set_string` silently does nothing there. NSPasteboard is
  AppKit and must run on the main thread, so the dictation flow calls
  `paste_text` on the GPUI foreground executor (never a main-thread sleep).
- **CI**: `.github/workflows/ci.yml` runs `cargo fmt --check` on Ubuntu and
  `cargo clippy --all-targets -- -D warnings` + `cargo test` on Windows and
  macOS. The macOS job is a compile check; runtime behavior is not exercised
  by CI.

## Testing notes

- Unit-testable pure logic: shortcut parsing (`hotkey::parse_shortcut`),
  resampling (`audio::resample`), WAV encoding / no-speech parsing in `stt.rs`.
- UI smoke test: run the app, open Settings from the tray, check the device
  list, assign a shortcut, save; then record with F8. The HUD must show the
  loading dots, waveform, and Thinking states without a window background.
- A real end-to-end test needs microphone speech: the no-speech tool returns an
  empty string for silence, so paste is intentionally skipped.
