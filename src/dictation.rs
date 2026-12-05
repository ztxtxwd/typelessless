//! The dictation feature model: owns the record → transcribe → paste flow,
//! the audio recorder, the GPUI foreground event loop, and the windows it
//! drives. Ported from the final Tauri backend (`recording.rs`).

use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex};

use gpui_kit::component::notification::Notification;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Context, Entity, Task, TitlebarOptions, WeakEntity,
    WindowBounds, WindowOptions,
};
use tray_icon::TrayIcon;

use crate::audio::{self, AudioRecorder};
use crate::config::{self, AppConfig};
use crate::hotkey::HotkeyRuntime;
use crate::hud::HudView;
use crate::platform;
use crate::settings::SettingsView;
use crate::state::{emit, AppEvent, DictationState, EventRx, EventTx};
use crate::stt::DoubaoEngine;

/// Strong application-lifetime handle to the dictation model.
///
/// GPUI entities are reference counted. Without a strong handle the model is
/// dropped when `launch` returns, taking the tray icon, the hotkey registration
/// and the event loop with it.
pub struct DictationHandle {
    _entity: Entity<Dictation>,
}

impl DictationHandle {
    pub fn new(entity: Entity<Dictation>) -> Self {
        Self { _entity: entity }
    }
}

impl gpui_kit::Global for DictationHandle {}

pub struct Dictation {
    config: AppConfig,
    recorder: Arc<Mutex<AudioRecorder>>,
    engine: Arc<DoubaoEngine>,
    tx: EventTx,
    state: DictationState,
    level: Option<Arc<AtomicU32>>,
    previous_app_pid: i32,
    hud: Entity<HudView>,
    hotkey: Option<HotkeyRuntime>,
    settings_window: Option<(AnyWindowHandle, WeakEntity<SettingsView>)>,
    tray: Option<TrayIcon>,
    _event_task: Task<()>,
}

impl Dictation {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cx: &mut Context<Self>,
        config: AppConfig,
        events: EventRx,
        tx: EventTx,
        hud: Entity<HudView>,
        tray: TrayIcon,
        hotkey: Option<HotkeyRuntime>,
    ) -> Self {
        let event_task = cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let alive = this
                    .update(cx, |this, cx| this.handle_event(event, cx))
                    .is_ok();
                if !alive {
                    break;
                }
            }
        });

        Self {
            config,
            recorder: Arc::new(Mutex::new(AudioRecorder::new())),
            engine: Arc::new(DoubaoEngine::new()),
            tx,
            state: DictationState::Idle,
            level: None,
            previous_app_pid: -1,
            hud,
            hotkey,
            settings_window: None,
            tray: Some(tray),
            _event_task: event_task,
        }
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn apply_config(&mut self, config: AppConfig) {
        self.config = config;
    }

    /// Register a new main shortcut (settings "Assign"/"Default"). The config
    /// is saved immediately, matching the Tauri build.
    pub fn change_shortcut(&mut self, shortcut: String) -> Result<(), String> {
        if let Some(hotkey) = &mut self.hotkey {
            hotkey.change(&shortcut)?;
        } else {
            self.hotkey = Some(HotkeyRuntime::new(&shortcut, self.tx.clone())?);
        }
        self.config.shortcut = shortcut;
        config::save_config_to_disk(&self.config)?;
        Ok(())
    }

    fn handle_event(&mut self, event: AppEvent, cx: &mut Context<Self>) {
        match event {
            AppEvent::HotkeyToggle => self.toggle(cx),
            AppEvent::CancelRecording => self.cancel_recording(cx),
            AppEvent::ConfirmRecording => self.confirm_recording(cx),
            AppEvent::OpenSettings => self.open_settings(None, cx),
            AppEvent::Quit => self.quit(cx),
            AppEvent::RecordingStarted => self.recording_started(cx),
            AppEvent::RecordingFailed(error) => self.recording_failed(error, cx),
            AppEvent::RecordingStopped {
                samples,
                sample_rate,
            } => self.recording_stopped(samples, sample_rate, cx),
            AppEvent::TranscriptionDone(result) => self.transcription_done(result, cx),
            AppEvent::PasteFinished(result) => match result {
                Ok(()) => log::info!("[paste] done"),
                Err(e) => self.show_error(format!("Paste failed: {e}"), cx),
            },
        }
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        match self.state {
            DictationState::Idle => self.start_recording(cx),
            DictationState::Recording => self.confirm_recording(cx),
            DictationState::Starting => log::info!("ignored toggle — audio device is starting"),
            DictationState::Processing => log::info!("ignored toggle — still processing"),
        }
    }

    fn start_recording(&mut self, cx: &mut Context<Self>) {
        self.previous_app_pid = platform::get_frontmost_pid();
        let device = self.config.audio_device.clone();
        let level = Arc::new(AtomicU32::new(0));
        self.level = Some(level.clone());
        self.state = DictationState::Starting;
        self.hud.update(cx, |hud, cx| hud.show_loading(cx));

        let recorder = self.recorder.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = recorder.lock().unwrap().start(&device, level);
            match result {
                Ok(()) => emit(&tx, AppEvent::RecordingStarted),
                Err(e) => emit(&tx, AppEvent::RecordingFailed(e)),
            }
        });
    }

    fn recording_started(&mut self, cx: &mut Context<Self>) {
        if self.state != DictationState::Starting {
            // A cancel raced the device start; make sure the stream is stopped.
            let recorder = self.recorder.clone();
            std::thread::spawn(move || {
                let _ = recorder.lock().unwrap().stop();
            });
            return;
        }
        self.state = DictationState::Recording;
        log::info!("recording…");
        if let Some(hotkey) = &mut self.hotkey {
            if let Err(e) = hotkey.register_escape() {
                log::warn!("{e}");
            }
        }
        if let Some(level) = self.level.clone() {
            self.hud
                .update(cx, |hud, cx| hud.begin_recording(level, cx));
        }
    }

    fn confirm_recording(&mut self, cx: &mut Context<Self>) {
        if self.state != DictationState::Recording {
            return;
        }
        self.state = DictationState::Processing;
        if let Some(hotkey) = &mut self.hotkey {
            hotkey.unregister_escape();
        }
        self.hud.update(cx, |hud, cx| hud.show_processing(cx));

        let recorder = self.recorder.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = recorder.lock().unwrap().stop();
            match result {
                Ok((samples, sample_rate)) => emit(
                    &tx,
                    AppEvent::RecordingStopped {
                        samples,
                        sample_rate,
                    },
                ),
                Err(e) => emit(
                    &tx,
                    AppEvent::RecordingFailed(format!("Recording failed: {e}")),
                ),
            }
        });
    }

    fn cancel_recording(&mut self, cx: &mut Context<Self>) {
        match self.state {
            DictationState::Starting | DictationState::Recording => {
                self.state = DictationState::Idle;
                if let Some(hotkey) = &mut self.hotkey {
                    hotkey.unregister_escape();
                }
                self.hud.update(cx, |hud, cx| hud.hide(cx));
                let recorder = self.recorder.clone();
                std::thread::spawn(move || {
                    let _ = recorder.lock().unwrap().stop();
                });
                let pid = self.previous_app_pid;
                std::thread::spawn(move || platform::activate_pid(pid));
                log::info!("recording cancelled");
            }
            DictationState::Processing => log::info!("ignored cancel — transcription in flight"),
            DictationState::Idle => {}
        }
    }

    fn recording_failed(&mut self, error: String, cx: &mut Context<Self>) {
        if self.state == DictationState::Idle {
            log::debug!("late recorder error after cancel: {error}");
            return;
        }
        log::error!("{error}");
        self.state = DictationState::Idle;
        if let Some(hotkey) = &mut self.hotkey {
            hotkey.unregister_escape();
        }
        self.hud.update(cx, |hud, cx| hud.hide(cx));
        self.show_error(error, cx);
    }

    fn recording_stopped(&mut self, samples: Vec<f32>, sample_rate: u32, cx: &mut Context<Self>) {
        if self.state != DictationState::Processing {
            return;
        }

        let duration_ms = if sample_rate > 0 {
            (samples.len() as f64 * 1000.0 / sample_rate as f64) as u64
        } else {
            0
        };
        let rms = if samples.is_empty() {
            0.0
        } else {
            (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
        };
        log::info!(
            "captured {} samples @ {}Hz ({}ms, rms={:.6})",
            samples.len(),
            sample_rate,
            duration_ms,
            rms
        );

        if rms < 1e-6 {
            self.state = DictationState::Idle;
            self.hud.update(cx, |hud, cx| hud.hide(cx));
            let pid = self.previous_app_pid;
            std::thread::spawn(move || platform::activate_pid(pid));
            let device = self.config.audio_device.clone();
            self.show_error(
                format!(
                    "No audio detected (device: \"{device}\"). Check that the device is connected, or grant microphone permission."
                ),
                cx,
            );
            return;
        }

        let samples_16k = audio::resample(&samples, sample_rate, 16_000);
        let config = self.config.clone();
        let prompt = build_prompt(&config.language);
        let engine = self.engine.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = engine.transcribe(
                &samples_16k,
                16_000,
                &config.api_key,
                &config.model,
                &prompt,
                &config.system_prompt,
            );
            emit(&tx, AppEvent::TranscriptionDone(result));
        });
    }

    fn transcription_done(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        self.state = DictationState::Idle;
        self.hud.update(cx, |hud, cx| hud.hide(cx));

        match result {
            Ok(text) => {
                log::info!("Doubao returned {} chars", text.chars().count());
                let pid = self.previous_app_pid;
                if text.is_empty() {
                    // The model called report_no_speech or treated it as silence.
                    std::thread::spawn(move || platform::activate_pid(pid));
                    return;
                }
                let tx = self.tx.clone();
                // The macOS pasteboard is AppKit and must be touched on the
                // main thread, so the paste runs on the foreground executor;
                // the delays are background timers, never main-thread sleeps.
                cx.spawn(async move |_this, cx| {
                    platform::activate_pid(pid);
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(200))
                        .await;
                    log::debug!(
                        "[paste] frontmost pid after focus restore: {} (target {pid})",
                        platform::get_frontmost_pid()
                    );
                    // macOS merges physically held modifiers into synthetic
                    // key events, which turns Cmd+V into a different chord and
                    // can fire another shortcut in the target app. Wait for
                    // the stop shortcut's keys to come up before pasting.
                    let deadline =
                        std::time::Instant::now() + std::time::Duration::from_millis(700);
                    while !platform::modifiers_released() && std::time::Instant::now() < deadline {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(20))
                            .await;
                    }
                    let result = match platform::paste_text(&text, pid) {
                        Ok(cleanup) => {
                            // Give the target time to read the clipboard before
                            // the previous contents go back; some Electron apps
                            // and terminals read it lazily.
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(800))
                                .await;
                            platform::finish_paste(cleanup);
                            Ok(())
                        }
                        Err(error) => Err(error),
                    };
                    emit(&tx, AppEvent::PasteFinished(result));
                })
                .detach();
            }
            Err(error) => {
                log::error!("transcription failed: {error}");
                self.show_error(format!("Transcription failed: {error}"), cx);
            }
        }
    }

    fn show_error(&mut self, message: String, cx: &mut Context<Self>) {
        log::error!("{message}");
        self.open_settings(Some(message), cx);
    }

    pub(crate) fn open_settings(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        if let Some((handle, view)) = &self.settings_window {
            if let Some(view) = view.upgrade() {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
                if let Some(error) = error {
                    view.update(cx, |view, cx| view.set_error(error.clone(), cx));
                    let _ = handle.update(cx, |_, window, cx| {
                        window.push_notification(
                            Notification::error(error).title("Typelessless"),
                            cx,
                        );
                    });
                }
                return;
            }
        }

        let model = cx.entity();
        let config = self.config.clone();
        let initial_error = error.clone();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(760.), px(680.)), cx)),
            window_min_size: Some(size(px(600.), px(520.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Typelessless 设置".into()),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            focus: true,
            show: true,
            ..WindowOptions::default()
        };

        let mut platform_handle = None;
        let opened = gpui_kit::open_window(options, cx, |window, cx| {
            platform_handle = platform::prepare_settings_window(window);
            let view = cx.new(|cx| {
                SettingsView::new(
                    window,
                    cx,
                    model.clone(),
                    config.clone(),
                    initial_error.clone(),
                )
            });
            window.activate_window();
            view
        });

        match opened {
            Ok((handle, view)) => {
                self.settings_window = Some((handle, view.downgrade()));
                if let Some(error) = error {
                    let _ = handle.update(cx, |_, window, cx| {
                        window.push_notification(
                            Notification::error(error).title("Typelessless"),
                            cx,
                        );
                    });
                }
                if let Some(platform_handle) = platform_handle {
                    platform::present_settings_window(platform_handle);
                }
            }
            Err(error) => log::error!("open settings window failed: {error}"),
        }
    }

    fn quit(&mut self, cx: &mut Context<Self>) {
        log::info!("quitting");
        if let Some(hotkey) = &mut self.hotkey {
            hotkey.unregister_escape();
        }
        self.tray = None;
        cx.quit();
    }
}

fn build_prompt(language: &str) -> String {
    match language {
        "en" => "Please process this audio.".to_string(),
        "fr" => "Veuillez traiter cet audio.".to_string(),
        _ => "请处理这段音频。".to_string(),
    }
}
