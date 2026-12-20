//! Version-pinned local speech. Only the optional engine and absent models are fetched.
//! Audio goes through stdin. No voice recordings or transcripts on disk.
use pixo_core::{http, paths};
use pixo_tools::hash::{hex, sha256_file};
use std::{
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
const URL: &str =
    "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip";
const HASH: &str = "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b";
const FAST: (&str, &str) = (
    "ggml-base-q5_1.bin",
    "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
);
const ACCURATE: (&str, &str) = (
    "ggml-small-q5_1.bin",
    "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
);
fn files(accurate: bool) -> (PathBuf, PathBuf, &'static str) {
    let engine = paths::tools_dir().join("speech-b5907/Release/whisper-cli.exe");
    let (name, hash) = if accurate { ACCURATE } else { FAST };
    let model = paths::data("speech").join(name);
    let old = paths::legacy_data_dir().join("speech").join(name);
    (
        engine,
        if !model.exists() && old.is_file() {
            old
        } else {
            model
        },
        hash,
    )
}
pub fn needs_setup(accurate: bool) -> Option<u32> {
    let (exe, model, _) = files(accurate);
    let mb = if exe.is_file() { 0 } else { 10 }
        + if model.is_file() {
            0
        } else if accurate {
            191
        } else {
            60
        };
    (mb > 0).then_some(mb)
}
fn matches(p: &Path, digest: &str, cancel: &AtomicBool) -> bool {
    sha256_file(p, &|| cancel.load(Ordering::Acquire))
        .is_some_and(|h| hex(&h).eq_ignore_ascii_case(digest))
}
fn fetch(url: &str, p: &Path, digest: &str, cancel: &AtomicBool) -> Result<(), String> {
    if !matches(p, digest, cancel) {
        http::download(url, p, &mut |bytes, _| {
            !cancel.load(Ordering::Acquire) && bytes <= 201_000_000
        })?;
        if !matches(p, digest, cancel) {
            return Err("Voice download did not pass verification.".into());
        }
    }
    Ok(())
}
pub fn setup(accurate: bool, cancel: &AtomicBool) -> Result<(), String> {
    let (exe, model, digest) = files(accurate);
    if !exe.is_file() {
        let tools = paths::tools_dir();
        let archive = tools.join("speech-b5907.zip");
        fetch(URL, &archive, HASH, cancel)?;
        let dest = tools.join("speech-b5907");
        std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
        let tar = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .ok_or("Windows folder unavailable")?
            .join("System32/tar.exe");
        let status = Command::new(tar)
            .creation_flags(0x08000000)
            .arg("-xf")
            .arg(&archive)
            .arg("-C")
            .arg(&dest)
            .args(["Release/*.dll", "Release/whisper-cli.exe"])
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() || !exe.is_file() {
            return Err("Could not install local speech".into());
        }
        let _ = std::fs::remove_file(archive);
    }
    if !model.is_file() {
        let file = if accurate { ACCURATE.0 } else { FAST.0 };
        fetch(
            &format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{file}"),
            &model,
            digest,
            cancel,
        )?;
    }
    Ok(())
}
pub fn transcribe(
    wav: Vec<u8>,
    accurate: bool,
    language: &str,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let (exe, model, digest) = files(accurate);
    if !matches(&model, digest, cancel) {
        return Err("Local speech model failed verification".into());
    }
    let language = language
        .split(['-', '_'])
        .next()
        .filter(|l| l.len() == 2 && l.bytes().all(|c| c.is_ascii_alphabetic()))
        .unwrap_or("auto");
    let mut proc = Command::new(&exe)
        .creation_flags(0x08000000)
        .current_dir(exe.parent().unwrap())
        .arg("-m")
        .arg(&model)
        .args(["-l", language, "-nt", "-np", "-otxt", "-of", "-", "-f", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdin = proc.stdin.take().unwrap();
    let stdout = proc.stdout.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&wav));
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        stdout.take(131072).read_to_string(&mut s).map(|_| s)
    });
    let start = Instant::now();
    loop {
        if cancel.load(Ordering::Acquire) || start.elapsed() > Duration::from_secs(90) {
            let _ = proc.kill();
            let _ = proc.wait();
            return Err("Local speech stopped".into());
        }
        if let Some(status) = proc.try_wait().map_err(|e| e.to_string())? {
            if !status.success() {
                return Err("Local transcription failed".into());
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    writer
        .join()
        .map_err(|_| "Speech input stopped")?
        .map_err(|e| e.to_string())?;
    let raw = reader
        .join()
        .map_err(|_| "Speech output stopped")?
        .map_err(|e| e.to_string())?;
    let text = raw.trim();
    if text.is_empty() || matches!(text, "[BLANK_AUDIO]" | "[Music]" | "(music)") {
        return Err("No speech detected".into());
    }
    Ok(text.to_owned())
}

#[test]
#[ignore = "requires isolated speech fixtures"]
fn local_audio_roundtrip() {
    assert!(paths::is_test_copy());
    let wav = std::fs::read(paths::data("sample.wav")).unwrap();
    let cancel = AtomicBool::new(false);
    setup(false, &cancel).unwrap();
    let heard = transcribe(wav, false, "en-US", &cancel).unwrap();
    assert!(heard.to_lowercase().contains("calculator"));
}
