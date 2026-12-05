// The speech engine: NVIDIA's Parakeet TDT 0.6B v3 (25 languages, it hears which one is spoken) and, for the
// Notetaker, a speaker diarizer (who speaks when). Both run on this PC through sherpa-onnx's own command-line
// programs, started only for a take and gone after it: no model stays in memory between takes.
//
// Nothing is downloaded until the Settings button: the sherpa-onnx release (github.com) and the models
// (huggingface.co) at pinned revisions, size and SHA-256 checked; the programs are checked again before each
// run. Audio lives in temp WAVs only while the engine runs. Ported from upstream Coucou (speech/mod.rs), which
// links sherpa-onnx into the app instead.

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};

use crate::core::archive::{hex, sha256_file};

pub const RATE: usize = 16_000;

pub struct Pinned {
    pub name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// sherpa-onnx v2.0.3, Windows x64, shared runtime, no TTS (it needs the VC++ runtime Coucou itself needs).
pub const RELEASE: Pinned = Pinned {
    name: "sherpa-onnx-v2.0.3-win-x64-shared-MD-Release-no-tts.tar.bz2",
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-win-x64-shared-MD-Release-no-tts.tar.bz2",
    size: 26_028_350,
    sha256: "88adaac47d3b3fe5b341634fd17f8287340d1b99e23ba1b5a57ffc0a2a38d0bc",
};
const RELEASE_DIR: &str = "sherpa-onnx-v2.0.3-win-x64-shared-MD-Release-no-tts/bin";
/// The only files kept from the release, each checked by hash before every run.
pub const PROGRAMS: [(&str, &str); 3] = [
    ("sherpa-onnx-offline.exe", "25ad58d9c935169903f78d006c08f79d2caa905a5d78fa09bf595260f4de216a"),
    ("sherpa-onnx-offline-speaker-diarization.exe", "8bf3da35d80d215f6177771f7d8152ac10d1f7bb997247e85cc54478dac58132"),
    ("onnxruntime.dll", "422d776ab0e3218260f7f628fcb84606aaa5c21116f720c8619a6da5e0b2e0f9"),
];
const OFFLINE: &str = "sherpa-onnx-offline.exe";
const DIARIZATION: &str = "sherpa-onnx-offline-speaker-diarization.exe";

/// Parakeet TDT 0.6B v3, int8 (~670 MB): what upstream pins.
pub const PARAKEET: [Pinned; 4] = [
    Pinned { name: "encoder.int8.onnx", url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/2bda32ec70b097a55adaa07d9a7173915b43cc78/encoder.int8.onnx", size: 652_184_281, sha256: "acfc2b4456377e15d04f0243af540b7fe7c992f8d898d751cf134c3a55fd2247" },
    Pinned { name: "decoder.int8.onnx", url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/2bda32ec70b097a55adaa07d9a7173915b43cc78/decoder.int8.onnx", size: 11_845_275, sha256: "179e50c43d1a9de79c8a24149a2f9bac6eb5981823f2a2ed88d655b24248db4e" },
    Pinned { name: "joiner.int8.onnx", url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/2bda32ec70b097a55adaa07d9a7173915b43cc78/joiner.int8.onnx", size: 6_355_277, sha256: "3164c13fc2821009440d20fcb5fdc78bff28b4db2f8d0f0b329101719c0948b3" },
    Pinned { name: "tokens.txt", url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/2bda32ec70b097a55adaa07d9a7173915b43cc78/tokens.txt", size: 93_939, sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d" },
];
/// pyannote segmentation + a speaker embedding (~30 MB): the Notetaker's "who speaks when".
pub const DIARIZER: [Pinned; 2] = [
    Pinned { name: "segmentation.int8.onnx", url: "https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0/resolve/9403a6902bb58e3d5ae8c7e77c3422de279db2e0/model.int8.onnx", size: 1_540_506, sha256: "d582f4b4c6b48205de7e0643c57df0df5615a3c176189be3fc461e9d18827b5d" },
    Pinned { name: "embedding.onnx", url: "https://huggingface.co/csukuangfj/speaker-embedding-models/resolve/0743f301363dec56491a490f6d6cbc9d67f9a3bf/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx", size: 28_281_164, sha256: "aa3cfc16963a10586a9393f5035d6d6b57e98d358b347f80c2a30bf4f00ceba2" },
];

pub fn dir() -> PathBuf {
    crate::core::settings::local_dir().join("voice").join("parakeet")
}
fn bin() -> PathBuf {
    dir().join("bin")
}
fn models() -> PathBuf {
    dir().join("models")
}

/// Total download, in MB, for the Settings button.
pub fn download_mb() -> u64 {
    (RELEASE.size + PARAKEET.iter().chain(&DIARIZER).map(|p| p.size).sum::<u64>()) / 1_000_000
}

/// A model file is checked by hash when it comes in; afterwards its size says it is still the same file
/// (hashing 650 MB before every take would cost seconds).
fn present(set: &[Pinned]) -> bool {
    set.iter().all(|p| std::fs::metadata(models().join(p.name)).is_ok_and(|m| m.len() == p.size))
}

/// The programs are small: hashed before every run, so a swapped exe or DLL never runs.
fn programs_ok() -> bool {
    PROGRAMS.iter().all(|(name, sha)| sha256_file(&bin().join(name)).is_ok_and(|h| h == *sha))
}

/// Dictation can run.
pub fn ready() -> bool {
    present(&PARAKEET) && programs_ok()
}

/// The Notetaker can also tell voices apart.
pub fn diarizer_ready() -> bool {
    present(&DIARIZER)
}

// ── Download (Settings button only) ──────────────────────────────────────────

static DOWNLOADING: AtomicBool = AtomicBool::new(false);
struct Busy;
impl Drop for Busy {
    fn drop(&mut self) {
        DOWNLOADING.store(false, Ordering::SeqCst);
    }
}

/// Emits `voice-download` {file, received, total} as it goes. Files already good are skipped.
pub async fn download(app: AppHandle) -> Result<(), String> {
    if DOWNLOADING.swap(true, Ordering::SeqCst) {
        return Err("Já há um download em andamento.".into());
    }
    let _busy = Busy;
    std::fs::create_dir_all(models()).map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::custom(|a| if a.previous().len() < 5 { a.follow() } else { a.error("redirecionamentos demais") }))
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;
    for p in PARAKEET.iter().chain(&DIARIZER) {
        let path = models().join(p.name);
        if std::fs::metadata(&path).is_ok_and(|m| m.len() == p.size) {
            continue;
        }
        let part = models().join(format!("{}.part", p.name));
        fetch(&client, &app, p, &part).await?;
        std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
    }
    if !programs_ok() {
        let part = dir().join(format!("{}.part", RELEASE.name));
        fetch(&client, &app, &RELEASE, &part).await?;
        let unpacked = crate::core::host::blocking(move || unpack(&part)).await;
        unpacked.and_then(|r| r)?;
    }
    remove_legacy();
    Ok(())
}

/// Takes the three files out of the release with Windows' own tar (bsdtar, which refuses `..` and absolute
/// names), checks each hash, and only then puts them in place.
fn unpack(archive: &Path) -> Result<(), String> {
    let tmp = dir().join("bin.tmp");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let tar = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join(r"System32\tar.exe");
    let mut cmd = Command::new(tar);
    cmd.arg("-xjf").arg(archive).arg("-C").arg(&tmp);
    for (name, _) in PROGRAMS {
        cmd.arg(format!("{RELEASE_DIR}/{name}"));
    }
    let status = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(0x0800_0000).status();
    let _ = std::fs::remove_file(archive);
    let fin = bin();
    let out = (|| {
        if !status.map_err(|e| e.to_string())?.success() {
            return Err("O tar do Windows não conseguiu abrir o pacote do sherpa-onnx.".to_string());
        }
        let from = tmp.join(RELEASE_DIR);
        for (name, sha) in PROGRAMS {
            if !sha256_file(&from.join(name)).is_ok_and(|h| h == sha) {
                return Err(format!("{name}: checksum não confere"));
            }
        }
        let _ = std::fs::remove_dir_all(&fin);
        std::fs::rename(&from, &fin).map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    out
}

/// The engines before Parakeet (Whistle, whisper.cpp): their ~90 MB are freed once Parakeet is in.
fn remove_legacy() {
    let voice = crate::core::settings::local_dir().join("voice");
    for f in ["whistle.cact", "needle.exe"] {
        let _ = std::fs::remove_file(voice.join(f));
    }
    let _ = std::fs::remove_dir_all(voice.join("whisper"));
}

/// Streams `p` into `part`, hashing as it goes; a wrong size or hash deletes the file.
async fn fetch(client: &reqwest::Client, app: &AppHandle, p: &Pinned, part: &Path) -> Result<(), String> {
    let mut resp = client.get(p.url).send().await.map_err(|_| format!("{}: falha ao baixar", p.name))?;
    if !resp.status().is_success() {
        return Err(format!("{}: HTTP {}", p.name, resp.status().as_u16()));
    }
    let res: Result<(), String> = async {
        let mut out = std::fs::File::create(part).map_err(|e| e.to_string())?;
        let (mut hash, mut got, mut said) = (Sha256::new(), 0u64, Instant::now());
        while let Some(piece) = resp.chunk().await.map_err(|_| format!("{}: falha ao baixar", p.name))? {
            got += piece.len() as u64;
            if got > p.size {
                return Err(format!("{}: maior do que deveria", p.name));
            }
            hash.update(&piece);
            out.write_all(&piece).map_err(|e| e.to_string())?;
            if said.elapsed() > Duration::from_millis(250) {
                said = Instant::now();
                let _ = app.emit("voice-download", serde_json::json!({ "file": p.name, "received": got, "total": p.size }));
            }
        }
        if got != p.size || hex(&hash.finalize()) != p.sha256 {
            return Err(format!("{}: checksum não confere, arquivo apagado", p.name));
        }
        Ok(())
    }
    .await;
    if res.is_err() {
        let _ = std::fs::remove_file(part);
    }
    res
}

// ── Running the programs ─────────────────────────────────────────────────────

/// Runs one program to completion, stdout captured. Err on timeout or stop (the child is killed).
fn run(mut cmd: Command, stop: &AtomicBool, timeout: Duration) -> Result<Vec<u8>, String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut pipe = child.stdout.take();
    // The reader drains stdout on its own thread, so a chatty program never fills the pipe while we wait.
    let (code, out) = std::thread::scope(|s| {
        let reader = s.spawn(move || {
            let mut out = Vec::new();
            if let Some(p) = pipe.as_mut() {
                let _ = p.read_to_end(&mut out);
            }
            out
        });
        let deadline = Instant::now() + timeout;
        let code = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status.code()),
                Ok(None) if Instant::now() < deadline && !stop.load(Ordering::SeqCst) => std::thread::sleep(Duration::from_millis(25)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        (code, reader.join().unwrap_or_default())
    });
    match code {
        None => Err("O motor de voz não respondeu a tempo.".into()),
        Some(Some(0)) => Ok(out),
        Some(c) => Err(format!("O motor de voz falhou (código {c:?}).")),
    }
}

fn threads() -> u32 {
    std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4)) as u32
}

pub fn wav(pcm: &[f32]) -> Vec<u8> {
    let n = (pcm.len() * 2) as u32;
    let mut v = Vec::with_capacity(44 + n as usize);
    v.extend(b"RIFF");
    v.extend((36 + n).to_le_bytes());
    v.extend(b"WAVEfmt ");
    v.extend(16u32.to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend((RATE as u32).to_le_bytes());
    v.extend((RATE as u32 * 2).to_le_bytes());
    v.extend(2u16.to_le_bytes());
    v.extend(16u16.to_le_bytes());
    v.extend(b"data");
    v.extend(n.to_le_bytes());
    for s in pcm {
        v.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    v
}

/// Temp files that go when dropped, whatever happens.
struct Temps(Vec<PathBuf>);
impl Drop for Temps {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}
fn temp(tag: &str, i: usize) -> PathBuf {
    std::env::temp_dir().join(format!("coucou-{tag}-{}-{i}.wav", std::process::id()))
}

/// Silence given to the model around each stretch. A dictation starts the moment the key goes down, the first
/// word already under way: without half a second of silence first Parakeet often starts in English and keeps
/// going (upstream's `a_sudden_start_keeps_its_language`).
const LEAD: usize = RATE / 2;
const TAIL: usize = RATE * 3 / 10;

fn padded(chunk: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0; LEAD];
    out.extend_from_slice(chunk);
    out.resize(out.len() + TAIL, 0.0);
    out
}

/// Files per run: one model load serves them all, and the command line stays well under Windows' 32K.
const BATCH: usize = 80;

/// One text per chunk, in order. Each run loads the model (~1.5 s) and decodes about 20x faster than real time.
pub fn transcribe_many(chunks: &[&[f32]], stop: &AtomicBool) -> Result<Vec<String>, String> {
    if !ready() {
        return Err("Modelo de voz ausente ou corrompido: baixe em Configurações → Voz.".into());
    }
    let m = models();
    let mut texts = Vec::with_capacity(chunks.len());
    for batch in chunks.chunks(BATCH) {
        let files = Temps((0..batch.len()).map(|i| temp("voice", texts.len() + i)).collect());
        let mut secs = 0usize;
        for (path, chunk) in files.0.iter().zip(batch) {
            std::fs::write(path, wav(&padded(chunk))).map_err(|e| e.to_string())?;
            secs += chunk.len() / RATE + 1;
        }
        let mut cmd = Command::new(bin().join(OFFLINE));
        cmd.arg(format!("--encoder={}", m.join("encoder.int8.onnx").display()))
            .arg(format!("--decoder={}", m.join("decoder.int8.onnx").display()))
            .arg(format!("--joiner={}", m.join("joiner.int8.onnx").display()))
            .arg(format!("--tokens={}", m.join("tokens.txt").display()))
            .arg("--model-type=nemo_transducer")
            .arg(format!("--num-threads={}", threads()))
            .args(&files.0)
            .current_dir(bin());
        // Load + about a second per 2 s of audio on a slow CPU.
        let out = run(cmd, stop, Duration::from_secs(60 + secs as u64 / 2))?;
        let got = parse_texts(&String::from_utf8_lossy(&out));
        if got.len() != batch.len() {
            return Err(format!("O motor de voz devolveu {} textos para {} trechos.", got.len(), batch.len()));
        }
        texts.extend(got);
    }
    Ok(texts)
}

/// A take of any length: cut where it is quietest near 28 s, each piece heard on its own.
pub fn transcribe(pcm: &[f32], stop: &AtomicBool) -> Result<String, String> {
    let pieces: Vec<&[f32]> = split(pcm, 28 * RATE).into_iter().map(|(a, b)| &pcm[a..b]).filter(|c| c.len() >= RATE / 4).collect();
    if pieces.is_empty() {
        return Ok(String::new());
    }
    Ok(transcribe_many(&pieces, stop)?.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" "))
}

/// Pure: sherpa-onnx-offline prints one JSON line per file, in the order given.
pub fn parse_texts(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter(|l| l.trim_start().starts_with('{'))
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .map(|v| v.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string())
        .collect()
}

/// Pure: (start, end) sample ranges covering all of `pcm`, none longer than `max`, each cut at the quietest
/// 100 ms window of its last third so a word is not split.
pub fn split(pcm: &[f32], max: usize) -> Vec<(usize, usize)> {
    const WIN: usize = RATE / 10;
    let mut out = Vec::new();
    let mut start = 0;
    while pcm.len() - start > max {
        let from = start + max * 2 / 3;
        let to = start + max - WIN;
        let quiet = (from..=to)
            .step_by(WIN / 2)
            .min_by(|a, b| energy(&pcm[*a..*a + WIN]).total_cmp(&energy(&pcm[*b..*b + WIN])))
            .map_or(start + max, |w| w + WIN / 2);
        out.push((start, quiet));
        start = quiet;
    }
    if start < pcm.len() {
        out.push((start, pcm.len()));
    }
    out
}

pub fn energy(s: &[f32]) -> f32 {
    (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt()
}

/// One speaker's turn from the diarizer, in seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub start: f64,
    pub end: f64,
    pub speaker: u32,
}

/// Who speaks when in a 16 kHz WAV. Empty when the diarizer is not there (the caller falls back to one voice).
pub fn diarize(wav: &Path, stop: &AtomicBool, audio_secs: u64) -> Result<Vec<Turn>, String> {
    if !diarizer_ready() || !programs_ok() {
        return Ok(Vec::new());
    }
    let m = models();
    let mut cmd = Command::new(bin().join(DIARIZATION));
    cmd.arg(format!("--segmentation.pyannote-model={}", m.join("segmentation.int8.onnx").display()))
        .arg(format!("--embedding.model={}", m.join("embedding.onnx").display()))
        // Higher than the default 0.5: one voice is not split in two over a call (upstream's value).
        .arg("--clustering.cluster-threshold=0.7")
        .arg(format!("--segmentation.num-threads={}", threads()))
        .arg(format!("--embedding.num-threads={}", threads()))
        .arg(wav)
        .current_dir(bin());
    let out = run(cmd, stop, Duration::from_secs(60 + audio_secs / 4))?;
    Ok(parse_turns(&String::from_utf8_lossy(&out)))
}

/// Pure: "0.031 -- 4.030 speaker_00" lines; anything else (the config, progress) is skipped.
pub fn parse_turns(stdout: &str) -> Vec<Turn> {
    stdout
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let start = it.next()?.parse().ok()?;
            (it.next()? == "--").then_some(())?;
            let end = it.next()?.parse().ok()?;
            let speaker = it.next()?.strip_prefix("speaker_")?.parse().ok()?;
            Some(Turn { start, end, speaker })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_downloads_are_https_sha256() {
        for p in PARAKEET.iter().chain(&DIARIZER).chain([&RELEASE]) {
            assert!(p.url.starts_with("https://"), "{}", p.name);
            assert_eq!(p.sha256.len(), 64);
            assert!(p.size > 0);
        }
        assert!(PARAKEET.iter().all(|p| p.url.contains("/resolve/2bda32ec70b097a55adaa07d9a7173915b43cc78/")), "pinned to one revision");
        assert!(PROGRAMS.iter().all(|(_, sha)| sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit())));
        assert!(download_mb() > 700 && download_mb() < 760);
    }

    #[test]
    fn texts_come_one_per_file_in_order() {
        let out = "{\"lang\": \"\", \"text\": \" Olá, tudo bem? \", \"tokens\": []}\nnoise\n{\"text\": \"\"}\n{\"text\": \"Second.\"}\n";
        assert_eq!(parse_texts(out), ["Olá, tudo bem?", "", "Second."]);
        assert!(parse_texts("").is_empty());
    }

    #[test]
    fn turns_are_read_and_the_rest_skipped() {
        let out = "OfflineSpeakerDiarizationConfig(...)\nStarted\n0.031 -- 4.030 speaker_00\n4.030 -- 4.570 speaker_01\nprogress 93.75%\nDuration : 21.388 s\n";
        assert_eq!(parse_turns(out), [Turn { start: 0.031, end: 4.03, speaker: 0 }, Turn { start: 4.03, end: 4.57, speaker: 1 }]);
    }

    #[test]
    fn a_long_take_is_cut_where_it_is_quiet() {
        let max = 28 * RATE;
        // 60 s of tone with a silence at 25 s and at 50 s.
        let mut pcm: Vec<f32> = (0..60 * RATE).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        for s in [25, 50] {
            pcm[s * RATE..s * RATE + RATE / 5].fill(0.0);
        }
        let parts = split(&pcm, max);
        assert_eq!(parts.first().unwrap().0, 0);
        assert_eq!(parts.last().unwrap().1, pcm.len());
        assert!(parts.windows(2).all(|w| w[0].1 == w[1].0), "no gap, no overlap");
        assert!(parts.iter().all(|(a, b)| b - a <= max));
        let cut = parts[0].1 as f32 / RATE as f32;
        assert!((25.0..25.2).contains(&cut), "cut at the silence, got {cut}");
        assert_eq!(split(&pcm[..RATE], max), [(0, RATE)]);
        assert!(split(&[], max).is_empty());
    }

    #[test]
    fn the_model_hears_silence_around_the_words() {
        let a = padded(&[0.5; 100]);
        assert_eq!(a.len(), LEAD + 100 + TAIL);
        assert!(a[..LEAD].iter().all(|&s| s == 0.0) && a[LEAD..LEAD + 100].iter().all(|&s| s == 0.5));
    }

    #[test]
    fn wav_header_and_length() {
        let w = wav(&[0.0, 1.0, -1.0]);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(w.len(), 44 + 6);
        assert_eq!(i16::from_le_bytes([w[46], w[47]]), 32767);
    }

    /// With the files in place: `COUCOU_SHERPA_ARCHIVE=<release .tar.bz2> COUCOU_TEST_WAV=<16 kHz mono WAV>
    /// cargo test --lib real_engine -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_engine_unpacks_and_transcribes() {
        if let Ok(archive) = std::env::var("COUCOU_SHERPA_ARCHIVE") {
            let tmp = dir().join("test.tar.bz2");
            std::fs::create_dir_all(dir()).unwrap();
            std::fs::copy(archive, &tmp).unwrap();
            unpack(&tmp).unwrap();
            assert!(!tmp.exists(), "the archive goes once unpacked");
        }
        assert!(ready(), "programs and Parakeet in place");
        let bytes = std::fs::read(std::env::var("COUCOU_TEST_WAV").unwrap()).unwrap();
        let pcm: Vec<f32> = bytes[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        let t0 = Instant::now();
        let text = transcribe(&pcm, &AtomicBool::new(false)).unwrap();
        println!("{:?} {text}", t0.elapsed());
        assert!(!text.is_empty());
    }
}
