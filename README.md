# Typelessless

A lightweight desktop app for global voice-to-text. Press **F8** anywhere to
start recording, press again to transcribe and paste the result into the active
application.

Speech is transcribed and polished by **Doubao** (Volcengine ARK Responses API),
so the result you paste is already cleaned-up text — filler words removed,
punctuation added, optional follow-up instructions honored.

This repository is the **GPUI Kit** migration of the previous Tauri v2 build.
The original Tauri app is preserved in git history — check out the
`tauri-final` tag to inspect it. This crate keeps its backend behavior and
replaces the webview UI, tray/shortcut plumbing and event IPC with GPUI + GPUI
Kit.

![demo](./demo.gif)

## Features

- **Global hotkey** (`F8` by default, rebindable in Settings) works from any
  application; **Esc** cancels while recording.
- **Audio input device selection** with capture-start confirmation (the pill
  shows a loading state until the device is actually recording).
- **Doubao transcription + polishing** in one round-trip, including inline
  instructions such as “改写成正式邮件” or “转成 bullet points”.
- **No-speech handling**: the model calls a `report_no_speech` tool for silent
  or noise-only audio, and nothing is pasted.
- **Focus capture/restore + text injection**: the app remembers the previously
  focused process, restores it, then injects the text — Unicode key events on
  Windows, and on macOS the clipboard plus a synthetic Cmd+V (which restores the
  previous pasteboard contents), because Chromium/Electron apps ignore Unicode
  strings on synthetic key events.
- **Recording pill HUD** ported from the Tauri overlay: ✕ / live waveform / ✓,
  three-dot loading state, and a shimmering “Thinking” state with progress fill.
- **Tray icon** (Settings / Quit) and a GPUI Kit settings window.
- Errors (device failure, no audio, transcription/paste failure) open Settings
  with a notification.

## Requirements

- Windows 10/11 or macOS 12+.
- Rust `1.100.1` (pinned in `rust-toolchain.toml`; GPUI Kit requires a recent
  standard library).
- macOS needs Accessibility permission for text injection; the app prompts on
  first launch, and the permission can be granted under System Settings →
  Privacy & Security → Accessibility.

## Build & Run

```powershell
cargo run --release
# binary: target\release\typelessless.exe (Windows)
#         target/release/typelessless     (macOS, bare binary)
```

macOS needs an `.app` bundle for microphone (TCC) permission. Build it with:

```bash
bash packaging/macos/bundle.sh
open dist/Typelessless.app
```

Release builds have no console on Windows; logs go to
`%USERPROFILE%\typelessless\typelessless.log` (`~/typelessless/typelessless.log`
on macOS). Debug builds log to stderr.

## Usage

1. **Launch** — Settings opens automatically when no API key is configured.
   Otherwise the app starts in the tray (macOS: menu bar, no Dock icon).
2. **Configure** — choose the microphone, paste a Doubao (ARK) API key, pick a
   model and language, optionally edit the system prompt, and assign a shortcut.
   On macOS, grant Accessibility permission when prompted.
3. **Record** — press the shortcut to start; the pill shows the loading dots and
   then the live waveform. Press the shortcut or ✓ to transcribe; press Esc or ✕
   to discard.
4. **Result** — the polished text is injected into the app that was focused
   before recording.

## Architecture

```
src/
├── main.rs        GPUI bootstrap, tray/hotkey creation, logging, panic hook
├── dictation.rs   Dictation entity: state machine, audio/transcription threads,
│                  focus restore, settings window lifecycle, errors
├── state.rs       AppEvent enum + async-channel
├── config.rs      JSON config at ~/typelessless/config.json
├── audio.rs       cpal capture on a dedicated thread, device selection, RMS
├── stt.rs         Doubao Responses API client (blocking), no-speech tool
├── platform/      OS glue: HUD presentation, settings activation, focus
│   ├── windows.rs   Win32/DWM/accent + AttachThreadInput + enigo Unicode keys
│   └── macos.rs     AppKit NSPanel + NSWorkspace + clipboard/Cmd+V paste + AX
├── hotkey.rs      Configurable global hotkey + temporary Esc registration
├── hud.rs         GPUI recording pill (loading / waveform / Thinking)
├── settings.rs    GPUI Kit settings window
└── tray.rs        tray-icon Settings / Quit
```

### Threading

- The GPUI main thread owns windows, the tray icon, the hotkey manager, and the
  foreground event loop.
- The audio device is opened on a dedicated thread (`cpal::Stream` stays there);
  `AudioRecorder::start` blocks until capture is confirmed (3s timeout).
- Recording stop and the blocking HTTP call run on worker threads; results come
  back as `AppEvent`s.
- The HUD is a direct `cx.open_window` view (no `gpui_base::Root`), because the
  component Root paints the theme window background and would break the pill's
  transparency. Its 240×160 window keeps 63 px of padding around the 114×34 pill
  so GPUI's drop shadow (expanded by `3 × blur + spread`) is not clipped.
- Windows: the HUD is `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, DWM chrome and the
  Win11 accent are disabled, and window work runs on a helper thread to avoid
  re-entering the GPUI App borrow. macOS: GPUI already creates a non-activating
  NSPanel at popup level; the platform layer keeps it visible while the
  accessory app is inactive and suppresses the panel's rectangular shadow.
- CI (`.github/workflows/ci.yml`) runs fmt, clippy and tests on Windows and
  macOS; the macOS job is the compile check for that platform.

### Configuration

`config.json` (created on first save):

```json
{
  "audio_device": "default",
  "language": "auto",
  "shortcut": "F8",
  "api_key": "",
  "model": "doubao-seed-2-0-lite-260428",
  "system_prompt": "…"
}
```

- `TYPELESSLESS_CONFIG_DIR` overrides the config directory (portable/testing).
- The shortcut string accepts `F1`–`F24`, letters, digits, `Space`, `Enter`,
  `Tab`, `Escape`, arrows, `Home`/`End`/`PageUp`/`PageDown`, punctuation, and
  `Ctrl`/`Alt`/`Shift`/`Super` modifiers.

### Doubao endpoint

The Responses API endpoint is fixed to
`https://ark.cn-beijing.volces.com/api/v3/responses`; the model is configurable.
Requests are non-streaming with `thinking.type = "disabled"`, carry a base64 WAV
data URL, and append the `report_no_speech` tool instructions to the configured
system prompt. WAV payloads above 25 MB are rejected.

## Packaging

`installer/typelessless.iss` builds a per-user Windows installer with Inno
Setup 6. GitHub Actions (`.github/workflows/release.yml`) builds
`dist/Typelessless-<version>-setup.exe` and an ad-hoc signed
`dist/Typelessless-<version>-macos.zip` on `v*` tags. Locally:

```powershell
cargo build --release
$version = (Get-Content Cargo.toml -TotalCount 5 | Select-String '^version = "(.*)"').Matches[0].Groups[1].Value
& "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" "/DMyAppVersion=$version" installer\typelessless.iss
```

The macOS bundle (`bash packaging/macos/bundle.sh`) is ad-hoc signed but not
notarized, so Gatekeeper still blocks the first launch: allow it under System
Settings → Privacy & Security → Open Anyway, or strip the quarantine flag with
`xattr -dr com.apple.quarantine /Applications/Typelessless.app`. The bundle is
signed as a whole (`codesign --force --sign -`) because the linker alone only
signs the Mach-O; without a resource seal macOS reports the download as
"damaged" rather than showing the unidentified-developer prompt. A Developer ID
signature and notarization would remove the prompt entirely, but need an Apple
Developer certificate, which this repository does not ship.

## Tauri reference

The previous Tauri app is kept in git history under the `tauri-final` tag
(`git show tauri-final:src-tauri/src/recording.rs`). It is not part of the GPUI
build.

## Credit & License

Typelessless is a fork of [Light Whisper](https://github.com/aluzed/light-whisper)
by Upgradists, used and redistributed under the MIT license. Original work ©
Upgradists / Light Whisper contributors; modifications © Typelessless
contributors. See [`LICENSE`](./LICENSE) in the original Tauri tree.

Audio is sent to Volcengine's ARK API for transcription. Read their terms before
using this on sensitive recordings.
