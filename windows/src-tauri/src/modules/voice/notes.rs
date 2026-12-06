// The Notetaker (module `notes`, which needs `voice`): records a call, your microphone and what the PC plays
// for the other people (WASAPI loopback), then writes the transcript person by person and a summary with the
// to-dos. No bot joins the call: tell the other people it is recorded.
//
// While recording, two WAVs grow in %LOCALAPPDATA%\Coucou\notes\<id>\ (never in memory: a call can last
// hours). Once stopped, on the same thread: the PC side goes through the diarizer (who speaks when), your
// microphone is cut where you speak, every piece goes through Parakeet (engine.rs), and your own `claude -p`
// writes the title, summary and to-dos (nothing else of Claude Code is loaded; no key of ours). The note is
// written as Markdown in Documents\Coucou\Notas and the audio is deleted. Whatever fails, the audio stays
// until the note is written: "Tentar de novo" processes it again.
// Ported in spirit from upstream Coucou (notes/), on the command-line engine.

use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

use super::engine::{self, energy, RATE};
use crate::core::host::{blocking, ModuleCtx, ModuleHost};
use crate::core::log;

/// A forgotten recording ends by itself.
const MAX_SECS: u64 = 4 * 3600;
const SILENT_STOP_SECS: u64 = 15 * 60;
/// Below this RMS a 30 ms frame is silence for the auto-stop.
const QUIET: f32 = 0.006;
/// The longest piece Parakeet is given at once.
const PIECE: usize = 28 * RATE;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Recording,
    Processing,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Line {
    pub speaker: String,
    /// Seconds from the start of the call.
    pub start: f64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub title: String,
    /// Milliseconds since 1970.
    pub start: u64,
    #[serde(default)]
    pub end: Option<u64>,
    pub status: Status,
    #[serde(default)]
    pub lines: Vec<Line>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub key_points: Vec<String>,
    #[serde(default)]
    pub todos: Vec<String>,
    #[serde(default)]
    pub error: Option<String>,
    /// Where the Markdown was written.
    #[serde(default)]
    pub markdown: Option<String>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn root() -> PathBuf {
    crate::core::settings::local_dir().join("notes")
}
fn note_dir(id: &str) -> PathBuf {
    root().join(id)
}
fn json_path(id: &str) -> PathBuf {
    note_dir(id).join("note.json")
}

/// Ids are ours (`n<ms>`): anything else never reaches a path.
fn valid_id(id: &str) -> bool {
    id.len() <= 24 && id.starts_with('n') && id[1..].bytes().all(|b| b.is_ascii_digit()) && id.len() > 1
}

fn load(id: &str) -> Option<Note> {
    serde_json::from_slice(&std::fs::read(json_path(id)).ok()?).ok()
}

fn save(note: &Note) {
    let _ = std::fs::create_dir_all(note_dir(&note.id));
    if let Ok(bytes) = serde_json::to_vec_pretty(note) {
        let _ = std::fs::write(json_path(&note.id), bytes);
    }
}

fn emit(app: &AppHandle, note: &Note, step: &str) {
    let _ = app.emit("notes-state", json!({ "id": note.id, "status": note.status, "step": step, "start": note.start, "error": note.error }));
}

// ── Recording ────────────────────────────────────────────────────────────────

struct Rec {
    id: String,
    stop: Arc<AtomicBool>,
}
static REC: Mutex<Option<Rec>> = Mutex::new(None);

/// A call is being recorded (the dictation keeps off the microphone meanwhile).
pub fn recording() -> bool {
    REC.lock().unwrap().is_some()
}

/// The hotkey: starts a recording, or stops the one going.
pub fn on_hotkey(app: &AppHandle) {
    let r = if recording() { notes_stop(app.state::<ModuleHost>()) } else { start(app).map(|_| ()) };
    if let Err(e) = r {
        let _ = app.emit("notes-state", json!({ "status": "failed", "error": e }));
    }
}

/// Module stop: the recording ends and is processed only if the module still runs; else it waits for "Tentar de novo".
pub fn stop() {
    if let Some(r) = REC.lock().unwrap().as_ref() {
        r.stop.store(true, Ordering::SeqCst);
    }
}

#[tauri::command]
pub fn notes_start(app: AppHandle) -> Result<String, String> {
    start(&app)
}

fn start(app: &AppHandle) -> Result<String, String> {
    let host = app.state::<ModuleHost>();
    host.require("notes")?;
    let ctx: Arc<ModuleCtx> = host.ctx("voice").ok_or("O módulo Voz está desligado nas Configurações.")?;
    if !engine::ready() {
        return Err("Baixe o Parakeet em Configurações → Voz antes de gravar.".into());
    }
    if super::voice::capturing() {
        return Err("O ditado está com o microfone: termine-o antes de gravar.".into());
    }
    let mut rec = REC.lock().unwrap();
    if rec.is_some() {
        return Err("Já há uma gravação em andamento.".into());
    }
    let start = now_ms();
    let note = Note { id: format!("n{start}"), title: "Chamada".into(), start, end: None, status: Status::Recording, lines: vec![], summary: None, key_points: vec![], todos: vec![], error: None, markdown: None };
    save(&note);
    let stop = Arc::new(AtomicBool::new(false));
    *rec = Some(Rec { id: note.id.clone(), stop: stop.clone() });
    drop(rec);
    log::line(format!("notes recording {}", note.id));
    emit(app, &note, "");
    let app2 = app.clone();
    let id = note.id.clone();
    ctx.spawn(move |module_stop| {
        let mut note = note;
        let recorded = capture(&note.id, &stop, &module_stop);
        *REC.lock().unwrap() = None;
        note.end = Some(now_ms());
        match recorded {
            Err(e) => fail(&app2, &mut note, e),
            // The module went off: the audio waits for "Tentar de novo".
            Ok(()) if module_stop.load(Ordering::SeqCst) => fail(&app2, &mut note, "Gravação interrompida; o áudio foi guardado.".into()),
            Ok(()) => process(&app2, &mut note, &module_stop),
        }
    });
    Ok(id)
}

fn fail(app: &AppHandle, note: &mut Note, error: String) {
    log::line(format!("notes {} failed: {error}", note.id));
    note.status = Status::Failed;
    note.error = Some(error);
    save(note);
    emit(app, note, "");
}

#[tauri::command]
pub fn notes_stop(host: tauri::State<ModuleHost>) -> Result<(), String> {
    host.require("notes")?;
    stop();
    Ok(())
}

/// A 16 kHz mono PCM16 WAV written as it grows; the sizes go in the header at the end.
struct WavOut {
    file: BufWriter<std::fs::File>,
    samples: u64,
}

impl WavOut {
    fn create(path: &Path) -> Result<Self, String> {
        let mut file = BufWriter::new(std::fs::File::create(path).map_err(|e| e.to_string())?);
        file.write_all(&engine::wav(&[])).map_err(|e| e.to_string())?;
        Ok(Self { file, samples: 0 })
    }

    fn push(&mut self, pcm: &[f32]) -> Result<(), String> {
        let bytes: Vec<u8> = pcm.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
        self.samples += pcm.len() as u64;
        self.file.write_all(&bytes).map_err(|e| e.to_string())
    }

    fn silence(&mut self, n: usize) -> Result<(), String> {
        self.push(&vec![0.0; n])
    }

    fn finish(mut self) -> Result<(), String> {
        let data = (self.samples * 2) as u32;
        self.file.seek(SeekFrom::Start(4)).map_err(|e| e.to_string())?;
        self.file.write_all(&(36 + data).to_le_bytes()).map_err(|e| e.to_string())?;
        self.file.seek(SeekFrom::Start(40)).map_err(|e| e.to_string())?;
        self.file.write_all(&data.to_le_bytes()).map_err(|e| e.to_string())?;
        self.file.flush().map_err(|e| e.to_string())
    }
}

/// Reads back a WAV this file wrote.
fn read_wav(path: &Path) -> Result<Vec<f32>, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path).and_then(|mut f| f.read_to_end(&mut bytes)).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(bytes.get(44..).unwrap_or_default().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect())
}

/// Linear resampling to 16 kHz mono, carried across packets.
struct Resampler {
    step: f64,
    pos: f64,
    last: f32,
}

impl Resampler {
    fn new(rate: u32) -> Self {
        Self { step: rate as f64 / RATE as f64, pos: 0.0, last: 0.0 }
    }

    /// `mono` at the source rate in, 16 kHz out. `pos` is where the next output sample falls, counted from this
    /// packet's first sample (-1 = the previous packet's last one).
    fn push(&mut self, mono: &[f32], out: &mut Vec<f32>) {
        if (self.step - 1.0).abs() < 1e-9 {
            out.extend_from_slice(mono);
            return;
        }
        let n = mono.len() as f64;
        let at = |i: isize| if i < 0 { self.last } else { mono[i as usize] };
        while self.pos + 1.0 < n {
            let i = self.pos.floor();
            let (a, b) = (at(i as isize), at(i as isize + 1));
            out.push(a + (b - a) * (self.pos - i) as f32);
            self.pos += self.step;
        }
        self.pos -= n;
        if let Some(l) = mono.last() {
            self.last = *l;
        }
    }
}

/// One shared-mode capture: the microphone (Windows converts it to 16 kHz mono) or the loopback of the
/// default output (its mix format, converted here).
struct Source {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: usize,
    float: bool,
    resampler: Resampler,
}

unsafe fn open(loopback: bool) -> Result<Source, String> {
    let werr = |e: windows::core::Error| format!("{}: {}", if loopback { "Som do PC" } else { "Microfone" }, e.message());
    let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(werr)?;
    let dev = en.GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole).map_err(werr)?;
    let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(werr)?;
    let (channels, float, bits, rate) = if loopback {
        let mix = client.GetMixFormat().map_err(werr)?;
        let f = *mix;
        // 0xFFFE = WAVE_FORMAT_EXTENSIBLE: the shared mix is 32-bit float in practice; 3 = IEEE float.
        let float = f.wFormatTag == 3 || (f.wFormatTag == 0xFFFE && f.wBitsPerSample == 32);
        let r = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 50_000_000, 0, mix, None);
        let shape = (f.nChannels.max(1) as usize, float, f.wBitsPerSample, f.nSamplesPerSec);
        CoTaskMemFree(Some(mix as *const _));
        r.map_err(werr)?;
        shape
    } else {
        let fmt = WAVEFORMATEX { wFormatTag: 3, nChannels: 1, nSamplesPerSec: RATE as u32, nAvgBytesPerSec: RATE as u32 * 4, nBlockAlign: 4, wBitsPerSample: 32, cbSize: 0 };
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 50_000_000, 0, &fmt, None)
            .map_err(werr)?;
        (1, true, 32, RATE as u32)
    };
    if !float && bits != 16 {
        return Err("Som do PC: formato de áudio não suportado.".into());
    }
    let capture: IAudioCaptureClient = client.GetService().map_err(werr)?;
    client.Start().map_err(werr)?;
    Ok(Source { client, capture, channels, float, resampler: Resampler::new(rate) })
}

impl Source {
    /// Everything waiting, at 16 kHz mono, into `out`; the loudness of what came.
    unsafe fn drain(&mut self, out: &mut WavOut) -> Result<f32, String> {
        let mut peak = 0f32;
        loop {
            match self.capture.GetNextPacketSize() {
                Ok(0) => return Ok(peak),
                Ok(_) => {}
                Err(e) => return Err(e.message().to_string()),
            }
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
            self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None).map_err(|e| e.message().to_string())?;
            let n = frames as usize;
            let mono: Vec<f32> = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                vec![0.0; n]
            } else if self.float {
                let s = std::slice::from_raw_parts(data as *const f32, n * self.channels);
                s.chunks_exact(self.channels).map(|c| c.iter().sum::<f32>() / self.channels as f32).collect()
            } else {
                let s = std::slice::from_raw_parts(data as *const i16, n * self.channels);
                s.chunks_exact(self.channels).map(|c| c.iter().map(|&x| x as f32 / 32768.0).sum::<f32>() / self.channels as f32).collect()
            };
            let _ = self.capture.ReleaseBuffer(frames);
            let mut pcm = Vec::with_capacity(n);
            self.resampler.push(&mono, &mut pcm);
            peak = peak.max(energy(&pcm));
            out.push(&pcm)?;
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

/// Records both sides until stopped, 4 h, or 15 min of silence on both.
fn capture(id: &str, stop: &AtomicBool, module_stop: &AtomicBool) -> Result<(), String> {
    let dir = note_dir(id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut mic_out = WavOut::create(&dir.join("mic.wav"))?;
    let mut sys_out = WavOut::create(&dir.join("sys.wav"))?;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut mic = open(false)?;
        let mut sys = open(true)?;
        let started = Instant::now();
        let mut last_sound = Instant::now();
        while !stop.load(Ordering::SeqCst) && !module_stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(30));
            let loud = mic.drain(&mut mic_out)?.max(sys.drain(&mut sys_out)?);
            // The loopback delivers nothing while nothing plays: the microphone is the clock, and the PC side is
            // filled with silence when it falls behind (less a margin for a packet still on its way).
            let behind = mic_out.samples.saturating_sub(sys_out.samples);
            if behind > RATE as u64 / 5 {
                sys_out.silence((behind - RATE as u64 / 10) as usize)?;
            }
            if loud >= QUIET {
                last_sound = Instant::now();
            }
            if started.elapsed().as_secs() >= MAX_SECS || last_sound.elapsed().as_secs() >= SILENT_STOP_SECS {
                break;
            }
        }
    }
    // Both sides end at the same instant: the PC side may have stopped short (nothing playing at the end).
    if sys_out.samples < mic_out.samples {
        let n = (mic_out.samples - sys_out.samples) as usize;
        sys_out.silence(n)?;
    }
    mic_out.finish()?;
    sys_out.finish()
}

// ── Processing ───────────────────────────────────────────────────────────────

/// Pure: where someone speaks in `pcm`, as sample ranges. 30 ms frames above a threshold set from the
/// recording's own noise floor, gaps under 0.6 s joined, pieces under 0.25 s dropped (a click), a little margin.
pub fn speech_spans(pcm: &[f32]) -> Vec<(usize, usize)> {
    const FRAME: usize = RATE * 3 / 100;
    let levels: Vec<f32> = pcm.chunks(FRAME).map(energy).collect();
    if levels.is_empty() {
        return Vec::new();
    }
    let mut sorted = levels.clone();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted[sorted.len() / 10];
    let threshold = (floor * 3.0).max(0.01);
    let (join, pad, min) = (RATE * 6 / 10 / FRAME, RATE * 15 / 100, RATE / 4);
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut quiet = usize::MAX;
    for (i, l) in levels.iter().enumerate() {
        if *l >= threshold {
            match spans.last_mut() {
                Some(last) if quiet <= join => last.1 = (i + 1) * FRAME,
                _ => spans.push((i * FRAME, (i + 1) * FRAME)),
            }
            quiet = 0;
        } else {
            quiet = quiet.saturating_add(1);
        }
    }
    spans
        .into_iter()
        .filter(|(a, b)| b - a >= min)
        .map(|(a, b)| (a.saturating_sub(pad), (b + pad).min(pcm.len())))
        .collect()
}

/// Pure: the diarizer's turns as sample ranges with a speaker, consecutive turns of one voice joined.
pub fn turn_spans(turns: &[engine::Turn], len: usize) -> Vec<(usize, usize, u32)> {
    let mut out: Vec<(usize, usize, u32)> = Vec::new();
    for t in turns {
        let (a, b) = (((t.start * RATE as f64) as usize).min(len), ((t.end * RATE as f64) as usize).min(len));
        if b <= a {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.2 == t.speaker && a <= last.1 + RATE / 2 => last.1 = b,
            _ => out.push((a, b, t.speaker)),
        }
    }
    out
}

/// Pure: lines in time order; a speaker's line that did not end its sentence takes the next one of the same
/// speaker (a piece cut at 28 s, a breath), within a minute.
pub fn merge_lines(mut lines: Vec<Line>) -> Vec<Line> {
    lines.retain(|l| !l.text.trim().is_empty());
    lines.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut out: Vec<Line> = Vec::new();
    for l in lines {
        let text = l.text.trim().to_string();
        match out.last_mut() {
            Some(last) if last.speaker == l.speaker && l.start - last.start < 60.0 && !last.text.ends_with(['.', '?', '!']) => {
                last.text.push(' ');
                last.text.push_str(&text);
            }
            _ => out.push(Line { text, ..l }),
        }
    }
    out
}

fn process(app: &AppHandle, note: &mut Note, stop: &AtomicBool) {
    note.status = Status::Processing;
    note.error = None;
    save(note);
    emit(app, note, "Separando as vozes…");
    match transcript(app, note, stop).map(|lines| {
        note.lines = lines;
        save(note);
    }) {
        Err(e) => return fail(app, note, e),
        Ok(()) if note.lines.is_empty() => return fail(app, note, "Ninguém falou na gravação (ou o microfone estava mudo).".into()),
        Ok(()) => {}
    }
    emit(app, note, "Resumindo com o Claude…");
    match summarize(&note.lines, stop) {
        Ok(s) => {
            note.title = s.title;
            note.summary = Some(s.summary);
            note.key_points = s.key_points;
            note.todos = s.todos;
        }
        // No summary is not a lost note: the transcript is written anyway, and the reason is kept.
        Err(e) => note.error = Some(format!("Sem resumo: {e}")),
    }
    match write_markdown(note) {
        Ok(path) => {
            note.markdown = Some(path.to_string_lossy().to_string());
            note.status = Status::Ready;
            save(note);
            for f in ["mic.wav", "sys.wav"] {
                let _ = std::fs::remove_file(note_dir(&note.id).join(f));
            }
            log::line(format!("notes {} ready, {} lines", note.id, note.lines.len()));
            emit(app, note, "");
        }
        Err(e) => fail(app, note, format!("Não consegui escrever a nota: {e}")),
    }
}

fn transcript(app: &AppHandle, note: &Note, stop: &AtomicBool) -> Result<Vec<Line>, String> {
    let dir = note_dir(&note.id);
    let mic = read_wav(&dir.join("mic.wav"))?;
    let sys = read_wav(&dir.join("sys.wav"))?;
    let secs = (sys.len() / RATE) as u64;
    let turns = engine::diarize(&dir.join("sys.wav"), stop, secs)?;
    // (speaker, start sample, end sample, which track)
    let mut pieces: Vec<(String, usize, usize, bool)> = Vec::new();
    let mut add = |who: String, (a, b): (usize, usize), mic_side: bool| {
        let mut s = a;
        while s < b {
            let e = (s + PIECE).min(b);
            pieces.push((who.clone(), s, e, mic_side));
            s = e;
        }
    };
    // shortcut: no echo cancelling; without headphones the other people's voices come back into the microphone
    // and are also written as "Você". Upgrade: drop mic spans that follow the PC side's waveform.
    for span in speech_spans(&mic) {
        add("Você".into(), span, true);
    }
    if turns.is_empty() {
        for span in speech_spans(&sys) {
            add("Outros".into(), span, false);
        }
    } else {
        for (a, b, who) in turn_spans(&turns, sys.len()) {
            add(format!("Pessoa {}", who + 1), (a, b), false);
        }
    }
    emit(app, note, &format!("Transcrevendo {} trechos…", pieces.len()));
    let chunks: Vec<&[f32]> = pieces.iter().map(|(_, a, b, m)| if *m { &mic[*a..*b] } else { &sys[*a..*b] }).collect();
    let texts = engine::transcribe_many(&chunks, stop)?;
    Ok(merge_lines(
        pieces.into_iter().zip(texts).map(|((speaker, a, _, _), text)| Line { speaker, start: a as f64 / RATE as f64, text }).collect(),
    ))
}

// ── Summary (the user's own Claude Code) ─────────────────────────────────────

#[derive(Debug)]
struct Summary {
    title: String,
    summary: String,
    key_points: Vec<String>,
    todos: Vec<String>,
}

const SYSTEM: &str = "Você resume transcrições de reuniões. Responda só com um objeto JSON, sem texto em volta, no idioma da conversa: {\"title\": \"título curto, até 8 palavras\", \"summary\": \"um parágrafo\", \"keyPoints\": [\"…\"], \"todos\": [\"tarefa, com o responsável quando dito\"]}. Listas vazias quando não houver nada. Não invente nada que não esteja na transcrição.";
/// Characters of transcript sent; a longer call keeps its start and end.
const MAX_TRANSCRIPT: usize = 120_000;

fn transcript_text(lines: &[Line]) -> String {
    let full: String = lines.iter().map(|l| format!("[{}] {}: {}\n", clock(l.start), l.speaker, l.text)).collect();
    if full.chars().count() <= MAX_TRANSCRIPT {
        return full;
    }
    let head: String = full.chars().take(MAX_TRANSCRIPT / 2).collect();
    let tail: String = full.chars().rev().take(MAX_TRANSCRIPT / 2).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{head}\n[… meio da conversa omitido …]\n{tail}")
}

pub(super) fn claude_exe() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .map(|h| PathBuf::from(h).join(r".local\bin\claude.exe"))
        .filter(|p| p.is_file())
        .or_else(|| crate::core::platform::find_on_path("claude"))
}

/// One `claude -p` run kept apart from the user's sessions: no settings (so no hooks), no MCP, no tools, no
/// session saved, in an empty folder of ours. Prompt on stdin.
fn summarize(lines: &[Line], stop: &AtomicBool) -> Result<Summary, String> {
    use std::os::windows::process::CommandExt;
    let exe = claude_exe().ok_or("o Claude Code não está instalado")?;
    let work = crate::core::settings::local_dir().join("notes").join("claude");
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["-p", "--output-format", "json", "--model", "sonnet", "--system-prompt", SYSTEM, "--tools", "", "--setting-sources", "", "--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands"])
        .current_dir(&work)
        .env("COUCOU_INTERNAL", "1")
        .env_remove("CLAUDECODE")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000);
    let out = run_print(cmd, format!("Transcrição:\n\n{}", transcript_text(lines)), stop)?;
    parse_summary(&out)
}

/// Runs a prepared `claude -p` (stdin and stdout piped): writes `prompt`, returns stdout. Killed after 5 min or on `stop`.
pub(super) fn run_print(mut cmd: std::process::Command, prompt: String, stop: &AtomicBool) -> Result<Vec<u8>, String> {
    let mut child = cmd.spawn().map_err(|e| format!("não consegui abrir o Claude Code: {e}"))?;
    let mut stdin = child.stdin.take();
    let mut stdout = child.stdout.take();
    let out = std::thread::scope(|s| {
        s.spawn(move || {
            if let Some(i) = stdin.as_mut() {
                let _ = i.write_all(prompt.as_bytes());
            }
        });
        let reader = s.spawn(move || {
            let mut v = Vec::new();
            if let Some(o) = stdout.as_mut() {
                let _ = o.read_to_end(&mut v);
            }
            v
        });
        let deadline = Instant::now() + Duration::from_secs(300);
        while child.try_wait().ok().flatten().is_none() {
            if Instant::now() > deadline || stop.load(Ordering::SeqCst) {
                let _ = child.kill();
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.wait();
        reader.join().unwrap_or_default()
    });
    Ok(out)
}

/// Pure: `claude -p --output-format json` → its `result`, which holds our JSON (maybe in a code fence).
fn parse_summary(stdout: &[u8]) -> Result<Summary, String> {
    let outer: Value = serde_json::from_slice(stdout).map_err(|_| "o Claude Code não respondeu".to_string())?;
    let result = outer.get("result").and_then(Value::as_str).unwrap_or_default();
    if outer.get("is_error").and_then(Value::as_bool) == Some(true) {
        return Err(if result.is_empty() { "o Claude Code recusou".into() } else { result.chars().take(200).collect() });
    }
    let body = result.get(result.find('{').unwrap_or(0)..=result.rfind('}').unwrap_or(0)).unwrap_or(result);
    let v: Value = serde_json::from_str(body).map_err(|_| "a resposta do Claude não veio no formato pedido".to_string())?;
    let list = |k: &str| v.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let title: String = v.get("title").and_then(Value::as_str).unwrap_or("Chamada").trim().chars().take(80).collect();
    Ok(Summary {
        title: if title.is_empty() { "Chamada".into() } else { title },
        summary: v.get("summary").and_then(Value::as_str).unwrap_or_default().trim().to_string(),
        key_points: list("keyPoints"),
        todos: list("todos"),
    })
}

// ── Markdown ─────────────────────────────────────────────────────────────────

fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Documents\Coucou\Notas (the user's Documents, wherever Windows keeps it).
fn notes_folder() -> PathBuf {
    use windows::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    let docs = unsafe { SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None) }.ok().and_then(|p| {
        let s = unsafe { p.to_string() }.ok();
        unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
        s.map(PathBuf::from)
    });
    docs.unwrap_or_else(|| crate::core::platform::home_dir().join("Documents")).join("Coucou").join("Notas")
}

/// Pure: a title as a file name (Windows' forbidden characters out).
fn file_safe(s: &str) -> String {
    let cleaned: String = s.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let words = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    words.trim_end_matches('.').chars().take(60).collect()
}

/// Pure: the note as Markdown.
pub fn markdown(note: &Note, when: &str) -> String {
    let mut md = format!("# {}\n\n{when}", note.title);
    if let Some(end) = note.end {
        md.push_str(&format!(" · {}", clock((end.saturating_sub(note.start)) as f64 / 1000.0)));
    }
    md.push_str("\n\n");
    if let Some(s) = note.summary.as_deref().filter(|s| !s.is_empty()) {
        md.push_str(&format!("## Resumo\n\n{s}\n\n"));
    }
    if !note.key_points.is_empty() {
        md.push_str("## Pontos-chave\n\n");
        note.key_points.iter().for_each(|p| md.push_str(&format!("- {p}\n")));
        md.push('\n');
    }
    if !note.todos.is_empty() {
        md.push_str("## Tarefas\n\n");
        note.todos.iter().for_each(|t| md.push_str(&format!("- [ ] {t}\n")));
        md.push('\n');
    }
    md.push_str("## Transcrição\n\n");
    for l in &note.lines {
        md.push_str(&format!("**{}** [{}]: {}\n\n", l.speaker, clock(l.start), l.text));
    }
    md
}

fn write_markdown(note: &Note) -> Result<PathBuf, String> {
    let t = crate::core::platform::local_time();
    let when = format!("{:04}-{:02}-{:02} {:02}h{:02}", t.year, t.month, t.day, t.hour, t.minute);
    let dir = notes_folder();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut path = dir.join(format!("{when} {}.md", file_safe(&note.title)));
    for n in 2.. {
        if !path.exists() {
            break;
        }
        path = dir.join(format!("{when} {} ({n}).md", file_safe(&note.title)));
    }
    std::fs::write(&path, markdown(note, &when)).map_err(|e| e.to_string())?;
    Ok(path)
}

// ── The island's list ────────────────────────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteRow {
    id: String,
    title: String,
    start: u64,
    end: Option<u64>,
    status: Status,
    error: Option<String>,
    todos: usize,
    has_markdown: bool,
}

/// The last 20 notes, newest first. A note left "recording" or "processing" by a Coucou that quit is shown failed.
#[tauri::command]
pub async fn notes_list(host: tauri::State<'_, ModuleHost>) -> Result<Vec<NoteRow>, String> {
    host.require("notes")?;
    let live = REC.lock().unwrap().as_ref().map(|r| r.id.clone());
    blocking(move || {
        let mut ids: Vec<String> = std::fs::read_dir(root()).map(|d| d.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| valid_id(n)).collect()).unwrap_or_default();
        ids.sort_by_key(|n| std::cmp::Reverse(n[1..].parse::<u64>().unwrap_or(0)));
        ids.into_iter()
            .filter_map(|id| load(&id))
            .take(20)
            .map(|n| {
                let stale = matches!(n.status, Status::Recording | Status::Processing) && live.as_deref() != Some(&n.id) && !PROCESSING.lock().unwrap().contains(&n.id);
                NoteRow {
                    has_markdown: n.markdown.as_deref().is_some_and(|p| Path::new(p).is_file()),
                    status: if stale { Status::Failed } else { n.status },
                    error: if stale { Some("O Coucou fechou antes de terminar; o áudio foi guardado.".into()) } else { n.error },
                    todos: n.todos.len(),
                    id: n.id,
                    title: n.title,
                    start: n.start,
                    end: n.end,
                }
            })
            .collect()
    })
    .await
}

/// Ids being processed again ("Tentar de novo"), so the list does not call them stale.
static PROCESSING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Opens the note's Markdown in the app Windows has for .md files.
#[tauri::command]
pub fn notes_open(host: tauri::State<ModuleHost>, id: String) -> Result<(), String> {
    host.require("notes")?;
    if !valid_id(&id) {
        return Err("Nota desconhecida.".into());
    }
    let path = load(&id).and_then(|n| n.markdown).filter(|p| Path::new(p).is_file()).ok_or("A nota não tem arquivo.")?;
    crate::core::platform::open_url(&path);
    Ok(())
}

#[tauri::command]
pub fn notes_folder_open(host: tauri::State<ModuleHost>) -> Result<(), String> {
    host.require("notes")?;
    let dir = notes_folder();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    crate::core::platform::reveal_folder(&dir.to_string_lossy());
    Ok(())
}

/// "Tentar de novo": a failed note whose audio is still there is processed again.
#[tauri::command]
pub fn notes_retry(app: AppHandle, id: String) -> Result<(), String> {
    let host = app.state::<ModuleHost>();
    host.require("notes")?;
    let ctx: Arc<ModuleCtx> = host.ctx("voice").ok_or("O módulo Voz está desligado nas Configurações.")?;
    if !valid_id(&id) || REC.lock().unwrap().as_ref().is_some_and(|r| r.id == id) {
        return Err("Nota desconhecida.".into());
    }
    let mut note = load(&id).ok_or("Nota desconhecida.")?;
    if !note_dir(&id).join("mic.wav").is_file() {
        return Err("O áudio dessa nota não está mais aqui.".into());
    }
    {
        let mut p = PROCESSING.lock().unwrap();
        if p.contains(&id) {
            return Ok(());
        }
        p.push(id.clone());
    }
    let app2 = app.clone();
    ctx.spawn(move |module_stop| {
        note.end.get_or_insert(now_ms());
        process(&app2, &mut note, &module_stop);
        PROCESSING.lock().unwrap().retain(|x| x != &note.id);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32) -> Vec<f32> {
        (0..(secs * RATE as f32) as usize).map(|i| (i as f32 * 0.07).sin() * 0.3).collect()
    }

    #[test]
    fn speech_is_found_between_silences() {
        let mut pcm = vec![0.0005; RATE]; // 1 s of room noise
        pcm.extend(tone(2.0)); // 1..3 s
        pcm.extend(vec![0.0005; RATE / 4]); // a short breath: joined
        pcm.extend(tone(1.0)); // 3.25..4.25 s
        pcm.extend(vec![0.0005; 2 * RATE]); // a real pause
        pcm.extend(tone(0.1)); // a click: too short
        pcm.extend(vec![0.0005; RATE]);
        let spans = speech_spans(&pcm);
        assert_eq!(spans.len(), 1, "{spans:?}");
        let (a, b) = (spans[0].0 as f32 / RATE as f32, spans[0].1 as f32 / RATE as f32);
        assert!((0.8..1.0).contains(&a) && (4.25..4.5).contains(&b), "{a} {b}");
        assert!(speech_spans(&[]).is_empty());
        assert!(speech_spans(&vec![0.0; RATE]).is_empty());
    }

    #[test]
    fn turns_of_one_voice_are_joined() {
        let t = |start, end, speaker| engine::Turn { start, end, speaker };
        let spans = turn_spans(&[t(0.0, 1.0, 0), t(1.2, 2.0, 0), t(2.0, 3.0, 1), t(5.0, 6.0, 1), t(9.0, 99.0, 0)], 10 * RATE);
        assert_eq!(spans, [(0, 2 * RATE, 0), (2 * RATE, 3 * RATE, 1), (5 * RATE, 6 * RATE, 1), (9 * RATE, 10 * RATE, 0)]);
    }

    #[test]
    fn lines_are_ordered_and_a_sentence_cut_in_two_is_joined() {
        let l = |speaker: &str, start, text: &str| Line { speaker: speaker.into(), start, text: text.into() };
        let merged = merge_lines(vec![l("Pessoa 1", 5.0, "Combinado."), l("Você", 0.0, "Então a gente"), l("Você", 1.5, "lança sexta."), l("Você", 9.0, " "), l("Você", 10.0, "Outra coisa.")]);
        assert_eq!(merged, [l("Você", 0.0, "Então a gente lança sexta."), l("Pessoa 1", 5.0, "Combinado."), l("Você", 10.0, "Outra coisa.")]);
    }

    #[test]
    fn the_summary_is_read_from_claudes_answer() {
        let answer = json!({ "is_error": false, "result": "```json\n{\"title\":\"Lançamento: sexta\",\"summary\":\"S.\",\"keyPoints\":[\"a\"],\"todos\":[\"João: notas\"]}\n```" });
        let s = parse_summary(answer.to_string().as_bytes()).unwrap();
        assert_eq!((s.title.as_str(), s.summary.as_str(), s.key_points.len(), s.todos[0].as_str()), ("Lançamento: sexta", "S.", 1, "João: notas"));
        assert!(parse_summary(br#"{"is_error":true,"result":"Not logged in"}"#).unwrap_err().contains("Not logged in"));
        assert!(parse_summary(b"nope").is_err());
        assert!(parse_summary(br#"{"result":"no json here"}"#).is_err());
    }

    #[test]
    fn the_markdown_reads_top_down() {
        let note = Note { id: "n1".into(), title: "Sexta".into(), start: 0, end: Some(65_000), status: Status::Ready, lines: vec![Line { speaker: "Você".into(), start: 61.0, text: "Oi.".into() }], summary: Some("Resumo.".into()), key_points: vec![], todos: vec!["Notas".into()], error: None, markdown: None };
        let md = markdown(&note, "2026-12-05 10h00");
        assert!(md.starts_with("# Sexta\n\n2026-12-05 10h00 · 01:05\n\n## Resumo\n\nResumo.\n\n## Tarefas\n\n- [ ] Notas\n\n## Transcrição\n\n**Você** [01:01]: Oi.\n"), "{md}");
        assert!(!md.contains("Pontos-chave"));
        assert_eq!(clock(3725.0), "1:02:05");
    }

    #[test]
    fn names_and_ids_are_safe() {
        assert_eq!(file_safe("A/B: c?  d."), "A B c d");
        assert!(valid_id("n1796500000000"));
        for bad in ["", "n", "x123", "n12a", "n..\\x", "n123456789012345678901234567"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn resampling_keeps_the_duration() {
        let mut r = Resampler::new(48_000);
        let mut out = Vec::new();
        for _ in 0..100 {
            r.push(&[0.25; 480], &mut out); // 10 ms packets
        }
        assert!((out.len() as i64 - RATE as i64).abs() <= 2, "{}", out.len());
        assert!(out.iter().all(|&s| (s - 0.25).abs() < 1e-6));
        let mut same = Resampler::new(RATE as u32);
        let mut o = Vec::new();
        same.push(&[0.1, 0.2], &mut o);
        assert_eq!(o, [0.1, 0.2]);
    }

    #[test]
    fn a_wav_written_in_pieces_reads_back() {
        let path = std::env::temp_dir().join(format!("coucou-notes-test-{}.wav", std::process::id()));
        let mut w = WavOut::create(&path).unwrap();
        w.push(&[0.5, -0.5]).unwrap();
        w.silence(3).unwrap();
        w.finish().unwrap();
        let back = read_wav(&path).unwrap();
        assert_eq!(back.len(), 5);
        assert!((back[0] - 0.5).abs() < 1e-3 && back[4] == 0.0);
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 10);
        let _ = std::fs::remove_file(path);
    }

    /// The whole processing on a real two-voice WAV (`COUCOU_TEST_CALL`), Claude's summary included:
    /// `cargo test --lib real_call -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_call_is_written_person_by_person() {
        let path = PathBuf::from(std::env::var("COUCOU_TEST_CALL").unwrap());
        let sys = read_wav(&path).unwrap();
        let stop = AtomicBool::new(false);
        let turns = engine::diarize(&path, &stop, (sys.len() / RATE) as u64).unwrap();
        println!("{turns:?}");
        let spans = turn_spans(&turns, sys.len());
        let chunks: Vec<&[f32]> = spans.iter().map(|(a, b, _)| &sys[*a..*b]).collect();
        let texts = engine::transcribe_many(&chunks, &stop).unwrap();
        let lines = merge_lines(spans.iter().zip(texts).map(|((a, _, w), text)| Line { speaker: format!("Pessoa {}", w + 1), start: *a as f64 / RATE as f64, text }).collect());
        for l in &lines {
            println!("{} [{}]: {}", l.speaker, clock(l.start), l.text);
        }
        assert!(lines.len() >= 2 && lines.iter().any(|l| l.speaker != lines[0].speaker));
        let s = summarize(&lines, &stop).unwrap();
        println!("{}
{}
{:?}
{:?}", s.title, s.summary, s.key_points, s.todos);
        assert!(!s.summary.is_empty());
    }

    /// Records 5 s of the real microphone and PC sound (play something meanwhile; the
    /// per-second print shows where it landed): `cargo test --lib real_capture
    /// -- --ignored --nocapture`. The files go in the system temp folder's notes dir, then are deleted.
    #[test]
    #[ignore]
    fn real_capture_records_both_sides_the_same_length() {
        let id = format!("n{}", now_ms());
        let stop = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_secs(5));
                stop.store(true, Ordering::SeqCst);
            });
            capture(&id, &stop, &AtomicBool::new(false)).unwrap();
        });
        let mic = read_wav(&note_dir(&id).join("mic.wav")).unwrap();
        let sys = read_wav(&note_dir(&id).join("sys.wav")).unwrap();
        println!("mic {:.2}s rms {:.4} | sys {:.2}s rms {:.4}", mic.len() as f32 / RATE as f32, energy(&mic), sys.len() as f32 / RATE as f32, energy(&sys));
        println!("PC side per second: {:?}", sys.chunks(RATE).map(|c| (energy(c) * 1000.0).round() / 1000.0).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(note_dir(&id));
        assert!((mic.len() as f32 / RATE as f32 - 5.0).abs() < 0.5, "mic length");
        assert!((mic.len() as i64 - sys.len() as i64).abs() < RATE as i64 / 10, "both sides on one clock");
        assert!(energy(&sys) > 0.001, "something played");
    }
}

