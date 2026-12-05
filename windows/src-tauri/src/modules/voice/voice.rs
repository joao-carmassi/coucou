// Voice input: a global hotkey toggles the microphone; the recording runs through silence until
// the user ends it (hotkey again or Enter on the card; Esc cancels) or the 10-minute safety cap hits, then is transcribed on-device
// by Parakeet through sherpa-onnx's command-line program (engine.rs), started for the take and gone after it,
// and the text goes to the island, which shows it on a card. Nothing is sent anywhere by this module; the
// engine is fetched only on the Settings button, pinned and SHA-256 checked.
//
// shortcut: a fixed loudness threshold (QUIET) only decides "was anything said at all"; a noisy room
// needs an adaptive threshold. There is no silence/no-speech auto-stop on purpose.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

use super::engine;
use crate::core::host::{blocking, ModuleCtx, ModuleHost};
use crate::core::hotkeys;
use crate::core::settings::Settings;

const RATE: usize = 16_000;
/// Hard safety cap so a forgotten recording cannot grow forever (~38 MB of f32); the only automatic stop.
const MAX_RECORD: usize = 10 * 60 * RATE;
const QUIET: f32 = 0.012;

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    /// Parakeet and its programs are installed and verified.
    pub ready: bool,
    /// The Notetaker's voice separation is installed too.
    pub diarizer_ready: bool,
    pub download_mb: u64,
    pub listening: bool,
    /// Why a hotkey could not be registered ("" = fine).
    pub hotkey_error: String,
}

fn emit_state(app: &AppHandle, state: &str, message: &str) {
    let _ = app.emit("voice-state", serde_json::json!({ "state": state, "message": message }));
}

// ── Commands ─────────────────────────────────────────────────────────────────

#[tauri::command]
pub fn voice_start(app: AppHandle, mode: Option<String>) -> Result<(), String> {
    start(&app, if mode.as_deref() == Some("assist") { Mode::Assist } else { Mode::Card })
}

/// Speaks a short confirmation with the system default voice (Settings → Voz → "Falar a confirmação").
/// One utterance at a time; stopped when the module stops.
#[tauri::command]
pub fn voice_speak(app: AppHandle, text: String) -> Result<(), String> {
    let host = app.state::<ModuleHost>();
    host.require("voice")?;
    let ctx: Arc<ModuleCtx> = host.ctx("voice").ok_or("O módulo Voz está desligado nas Configurações.")?;
    let text: String = text.chars().take(200).collect(); // a confirmation, never a reading of long text
    ctx.spawn(move |module_stop| speak(&text, &module_stop));
    Ok(())
}

fn speak(text: &str, module_stop: &AtomicBool) {
    use windows::core::HSTRING;
    use windows::Win32::Media::Speech::{ISpVoice, SpVoice, SPF_ASYNC, SPF_PURGEBEFORESPEAK, SPVOICESTATUS};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(v) = CoCreateInstance::<_, ISpVoice>(&SpVoice, None, CLSCTX_ALL) else { return };
        if v.Speak(&HSTRING::from(text), (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0) as u32, None).is_err() {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        // shortcut: polls every 50 ms while it speaks (a few seconds at most); upgrade to the voice's notify event if it ever matters.
        while Instant::now() < deadline && !module_stop.load(Ordering::SeqCst) {
            let mut st = SPVOICESTATUS::default();
            if v.GetStatus(&mut st, std::ptr::null_mut()).is_err() || st.dwRunningState & 2 == 0 {
                return; // 2 = SPRS_IS_SPEAKING
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = v.Speak(windows::core::PCWSTR::null(), SPF_PURGEBEFORESPEAK.0 as u32, None);
    }
}

#[tauri::command]
pub fn voice_stop() {
    stop()
}

/// Esc while listening: stop and throw the audio away (no transcription).
#[tauri::command]
pub fn voice_cancel() {
    cancel()
}

#[tauri::command]
pub async fn voice_model_status() -> VoiceStatus {
    blocking(|| VoiceStatus {
        ready: engine::ready(),
        diarizer_ready: engine::diarizer_ready(),
        download_mb: engine::download_mb(),
        listening: CAPTURING.load(Ordering::SeqCst),
        hotkey_error: hotkeys::error(),
    })
    .await
    .unwrap_or_default()
}

/// Settings → "Baixar Parakeet". Emits `voice-download` {file, received, total} as it goes.
#[tauri::command]
pub async fn voice_download_model(app: AppHandle) -> Result<(), String> {
    app.state::<ModuleHost>().require("voice")?;
    engine::download(app).await
}

// ── Capture + transcription ──────────────────────────────────────────────────

/// "Silenciar outros apps", copied from the settings by `configure` (module start and every apply).
static HUSH: AtomicBool = AtomicBool::new(true);

pub fn configure(s: &Settings) {
    HUSH.store(super::cfg::hush(s), Ordering::SeqCst);
}

static CAPTURING: AtomicBool = AtomicBool::new(false);

/// The microphone is taken by a dictation (the Notetaker waits for it to end).
pub fn capturing() -> bool {
    CAPTURING.load(Ordering::SeqCst)
}
static STOP: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn stop() {
    STOP.store(true, Ordering::SeqCst);
}

/// Stop and throw the audio away (no transcription).
pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
    stop()
}

/// Who asked for the take: the card (hotkey), or Flow (dictate into the window `target` that was in front).
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Card,
    /// The assistant hotkey: the text is matched against the registered actions (in the island), not sent to Claude.
    Assist,
    Flow { target: isize },
}

/// Flow's status line and meter: `voice-flow` {state: listening|transcribing|pasted|moved|error|idle, chars, message}.
fn emit_flow(app: &AppHandle, state: &str, chars: usize, message: &str) {
    let _ = app.emit("voice-flow", serde_json::json!({ "state": state, "chars": chars, "message": message }));
}

/// The assistant hotkey: ends the recording in progress; otherwise the island starts an `assist` take.
pub fn on_assist_hotkey(app: &AppHandle) {
    if CAPTURING.load(Ordering::SeqCst) {
        return stop();
    }
    let _ = app.emit("voice-assist-hotkey", ());
}

/// Called from the Flow key thread. Flow never opens the card and never takes focus.
pub fn start_flow(app: &AppHandle, target: isize) -> Result<(), String> {
    if CAPTURING.load(Ordering::SeqCst) {
        return Err("ocupado".into()); // a card take (or a Flow take) is running: say nothing
    }
    super::flow::ACTIVE.store(true, Ordering::SeqCst);
    let r = start(app, Mode::Flow { target });
    if let Err(m) = &r {
        super::flow::ACTIVE.store(false, Ordering::SeqCst);
        emit_flow(app, "error", 0, m);
    }
    r
}

/// The hotkey: ends the recording in progress; otherwise the island decides (`voice-hotkey`): it reopens
/// a transcript waiting there, or calls `voice_start`. Runs on the main thread.
pub fn on_hotkey(app: &AppHandle) {
    if CAPTURING.load(Ordering::SeqCst) {
        return stop();
    }
    let _ = app.emit("voice-hotkey", ());
}

fn start(app: &AppHandle, mode: Mode) -> Result<(), String> {
    let host = app.state::<ModuleHost>();
    host.require("voice")?;
    let ctx: Arc<ModuleCtx> = host.ctx("voice").ok_or("O módulo Voz está desligado nas Configurações.")?;
    if super::notes::recording() {
        return Err("O Notetaker está gravando: pare a gravação para ditar.".into());
    }
    if !engine::ready() {
        return Err("Modelo de voz ausente: baixe em Configurações → Voz.".into());
    }
    if CAPTURING.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    STOP.store(false, Ordering::SeqCst);
    CANCEL.store(false, Ordering::SeqCst);
    let app = app.clone();
    ctx.spawn(move |module_stop| {
        let state = |s: &str| match mode {
            Mode::Card | Mode::Assist => emit_state(&app, s, ""),
            Mode::Flow { .. } => emit_flow(&app, s, 0, ""),
        };
        state("listening");
        let max = if matches!(mode, Mode::Flow { .. }) { super::flow::MAX_SECS * RATE } else { MAX_RECORD };
        let recorded = {
            let _quiet = super::hush::hush(HUSH.load(Ordering::SeqCst)); // the other apps' sound comes back when the mic closes
            record(&app, &module_stop, max)
        };
        super::flow::ACTIVE.store(false, Ordering::SeqCst); // Esc is Esc again
        let result = recorded.and_then(|pcm| match pcm {
            Some(pcm) if !CANCEL.load(Ordering::SeqCst) => {
                state("transcribing");
                engine::transcribe(&pcm, &module_stop).map(|t| Some((t, String::new())))
            }
            _ => Ok(None),
        });
        if let Mode::Flow { target } = mode {
            match result {
                Ok(Some((text, language))) if !text.is_empty() && !module_stop.load(Ordering::SeqCst) => match super::flow::paste(&text, target) {
                    Ok(()) => emit_flow(&app, "pasted", text.chars().count(), ""),
                    Err(m) => {
                        // Not pasted (another window is in front, or the clipboard refused): the text waits on the card.
                        let _ = app.emit("voice-text", serde_json::json!({ "text": text, "language": language }));
                        if m == "moved" { emit_flow(&app, "moved", 0, "") } else { emit_flow(&app, "error", 0, &m) }
                    }
                },
                Err(m) => emit_flow(&app, "error", 0, &m),
                _ => emit_flow(&app, "idle", 0, ""),
            }
            CAPTURING.store(false, Ordering::SeqCst);
            return;
        }
        CAPTURING.store(false, Ordering::SeqCst);
        if module_stop.load(Ordering::SeqCst) {
            return; // the module went off: the card is gone too
        }
        match result {
            Ok(Some(t)) if !t.0.is_empty() => {
                let kind = if mode == Mode::Assist { "assist" } else { "card" };
                let _ = app.emit("voice-text", serde_json::json!({ "text": t.0, "language": t.1, "mode": kind }));
                emit_state(&app, "idle", "");
            }
            Ok(_) => emit_state(&app, "idle", ""),
            Err(m) => emit_state(&app, "error", &m),
        }
    });
    Ok(())
}

/// Records until the user stops it or `max` samples. None = nothing said.
/// The microphone is open (and the 30 ms loop runs) only inside this function.
fn record(app: &AppHandle, module_stop: &AtomicBool, max: usize) -> Result<Option<Vec<f32>>, String> {
    let werr = |e: windows::core::Error| format!("Microfone: {}", e.message());
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(werr)?;
        let dev = en.GetDefaultAudioEndpoint(eCapture, eConsole).map_err(werr)?;
        let ac: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(werr)?;
        let fmt = WAVEFORMATEX {
            wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
            nChannels: 1,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * 4,
            nBlockAlign: 4,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        // Windows converts to 16 kHz mono itself, so there is no resampling code here.
        ac.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            50_000_000,
            0,
            &fmt,
            None,
        )
        .map_err(werr)?;
        let cap: IAudioCaptureClient = ac.GetService().map_err(werr)?;
        ac.Start().map_err(werr)?;

        let (mut phrase, mut spoke) = (Vec::<f32>::new(), false);
        let (mut peak, mut ticks) = (0f32, 0u32);
        let mut out = Ok(());
        'run: while !STOP.load(Ordering::SeqCst) && !module_stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(30));
            ticks += 1;
            if ticks % 3 == 0 {
                let _ = app.emit("voice-level", (peak * 6.0).min(1.0));
                peak = 0.0;
            }
            loop {
                match cap.GetNextPacketSize() {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) => {
                        out = Err(werr(e));
                        break 'run;
                    }
                }
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                if let Err(e) = cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None) {
                    out = Err(werr(e));
                    break 'run;
                }
                let chunk: Vec<f32> = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    vec![0.0; frames as usize]
                } else {
                    std::slice::from_raw_parts(data as *const f32, frames as usize).to_vec()
                };
                let _ = cap.ReleaseBuffer(frames);
                let rms = (chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len().max(1) as f32).sqrt();
                peak = peak.max(rms);
                spoke |= rms >= QUIET;
                phrase.extend(chunk);
                if phrase.len() >= max {
                    break 'run;
                }
            }
        }
        let _ = ac.Stop(); // the microphone is closed before the engine runs
        out?;
        Ok(spoke.then_some(phrase))
    }
}
