use async_channel::{Receiver, Sender};

/// What the dictation flow is currently doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictationState {
    Idle,
    /// Overlay is visible while the audio device starts capturing.
    Starting,
    Recording,
    Processing,
}

#[derive(Debug)]
pub enum AppEvent {
    HotkeyToggle,
    /// HUD ✕ / Esc: discard the current take.
    CancelRecording,
    /// HUD ✓ / second hotkey press: stop and transcribe.
    ConfirmRecording,
    OpenSettings,
    Quit,
    /// The audio device is now actively capturing.
    RecordingStarted,
    /// Starting or stopping the recorder failed.
    RecordingFailed(String),
    /// The capture thread stopped and produced raw f32 samples.
    RecordingStopped {
        samples: Vec<f32>,
        sample_rate: u32,
    },
    /// Transcription finished (blocking HTTP on a worker thread).
    TranscriptionDone(Result<String, String>),
    /// Focus restore + Unicode injection finished.
    PasteFinished(Result<(), String>),
}

pub type EventTx = Sender<AppEvent>;
pub type EventRx = Receiver<AppEvent>;

pub fn channel() -> (EventTx, EventRx) {
    async_channel::unbounded()
}

pub fn emit(tx: &EventTx, event: AppEvent) {
    let _ = tx.try_send(event);
}
