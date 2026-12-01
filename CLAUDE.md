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

- Toolchain: `rust-toolchain.toml` pins Rust `1.100.1` (GPUI Kit's `gpui-pre`
  uses a newer standard-library API).
- Windows-only: the HUD uses Win32 window composition, DWM, region/focus APIs.
- Release builds have no console; logs go to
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
src/paste.rs       Win32 focus capture/restore (AttachThreadInput) and Unicode
                   text injection via enigo (no clipboard/Ctrl+V).
src/hotkey.rs      HotkeyRuntime: configurable main shortcut + temporary Escape
                   registration while recording; shortcut string parser.
src/hud.rs         GPUI pill HUD: loading dots / waveform / Thinking + progress.
src/settings.rs    GPUI Kit settings: device, key, model, language, system
                   prompt, shortcut assign/default, save.
src/tray.rs        tray-icon menu (Settings/Quit) and bundled PNG icon.
```

## Data flow

```
F8 (or configured shortcut)
  → Dictation::start_recording (capture foreground PID)
  → HUD loading; AudioRecorder::start on worker thread (blocks until capture)
  → RecordingStarted → HUD waveform; Esc registered
F8 again / ✓
  → stop recorder on worker thread → RecordingStopped { f32 samples, rate }
  → RMS silence check → resample 16k → DoubaoEngine::transcribe (worker thread)
  → TranscriptionDone → HUD hidden
  → activate_pid(previous) → 200ms → enigo Unicode text injection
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
- **Focus restore**: capture `GetForegroundWindow` PID before starting;
  `activate_pid` restores it with `AttachThreadInput` before injection. Do not
  call `Window::set_focus` on the HUD/settings during recording.
- **HUD transparency**: open the HUD window with `cx.open_window`, NOT
  `gpui_kit::open_window` — the component `Root` plugin paints the theme window
  background (opaque) behind the pill. The window also disables DWM chrome and
  the Win11 accent policy; keep those calls if restructuring the HUD.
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
- **Paste path is Unicode injection** (`enigo.text`), not clipboard + Ctrl+V.

## Testing notes

- Unit-testable pure logic: shortcut parsing (`hotkey::parse_shortcut`),
  resampling (`audio::resample`), WAV encoding / no-speech parsing in `stt.rs`.
- UI smoke test: run the app, open Settings from the tray, check the device
  list, assign a shortcut, save; then record with F8. The HUD must show the
  loading dots, waveform, and Thinking states without a window background.
- A real end-to-end test needs microphone speech: the no-speech tool returns an
  empty string for silence, so paste is intentionally skipped.
