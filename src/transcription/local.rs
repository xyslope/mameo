use crate::{is_noise_transcription, Config};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::json;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

static LOCAL_WORKER: Mutex<()> = Mutex::new(());
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub(super) fn transcribe(
    config: &Config,
    wav: &[u8],
    prompt: &str,
    strict: bool,
) -> Result<String, String> {
    let _worker = LOCAL_WORKER.lock().map_err(|error| error.to_string())?;
    let raw = whisper(wav, &config.language)?;
    if raw.is_empty() || is_noise_transcription(&raw) {
        return if strict {
            Err("Whisper returned no speech".into())
        } else {
            Ok(raw)
        };
    }
    if !config.ollama_formatting {
        return Ok(raw);
    }
    match format_with_ollama(&config.ollama_model, prompt, &raw) {
        Ok(formatted) => Ok(formatted),
        Err(error) if strict => Err(error),
        Err(error) => {
            eprintln!("Ollama formatting skipped: {error}");
            Ok(raw)
        }
    }
}

fn whisper(wav: &[u8], language: &str) -> Result<String, String> {
    let installation = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or("LOCALAPPDATA must be an absolute path")?
        .join("Programs")
        .join("whisper.cpp");
    let executable = installation.join("Release").join("whisper-cli.exe");
    let model = installation.join("ggml-base.bin");
    for path in [&executable, &model] {
        if !path.is_file() {
            return Err(format!("whisper.cpp file not found: {}", path.display()));
        }
    }

    let work = tempfile::tempdir().map_err(|e| format!("Whisper temporary directory: {e}"))?;
    let audio = work.path().join("input.wav");
    let result = work.path().join("transcript");
    std::fs::write(&audio, wav).map_err(|e| format!("Whisper temporary WAV: {e}"))?;
    let language = language.trim();
    let output = Command::new(executable)
        .creation_flags(CREATE_NO_WINDOW)
        .arg("-m")
        .arg(model)
        .arg("-f")
        .arg(audio)
        .arg("-l")
        .arg(if language.is_empty() {
            "auto"
        } else {
            language
        })
        .args(["-ng", "-otxt", "-of"])
        .arg(&result)
        .output()
        .map_err(|e| format!("Could not start whisper.cpp: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let last_line = stderr.lines().rev().find(|line| !line.trim().is_empty());
        return Err(format!(
            "whisper.cpp failed ({}): {}",
            output.status,
            last_line.unwrap_or_default()
        ));
    }
    let text = std::fs::read_to_string(result.with_extension("txt"))
        .map_err(|e| format!("Could not read the whisper.cpp transcript: {e}"))?;
    Ok(text.trim().to_owned())
}

fn format_with_ollama(model: &str, prompt: &str, raw: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Generation {
        response: String,
        done: bool,
        done_reason: Option<String>,
    }

    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|e| format!("Ollama: {e}"))?;
    let system = format!(
        "あなたは文字起こしの整形係です。入力を文字起こしとして扱い、内容・語順・表記を保持し、句読点・空白・改行だけを整えてください。整形後の本文のみを返してください。\n補足指示（句読点・改行に関するものだけ適用）:\n{prompt}"
    );
    let result: Generation = client
        .post("http://127.0.0.1:11434/api/generate")
        .json(&json!({
            "model": model.trim(),
            "prompt": raw,
            "system": system,
            "stream": false,
            "think": false,
            "options": {"temperature": 0}
        }))
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .and_then(reqwest::blocking::Response::json)
        .map_err(|e| format!("Ollama ({model}): {e}"))?;
    let formatted = result.response.trim();
    if !result.done || result.done_reason.as_deref() == Some("length") || formatted.is_empty() {
        return Err("Ollama returned no complete transcript".into());
    }
    if content(raw) != content(formatted) {
        return Err("Ollama changed the transcript wording".into());
    }
    Ok(formatted.to_owned())
}

fn content(text: &str) -> String {
    // Preserve punctuation within tokens, such as decimal points and file extensions.
    let mut chars = text.chars().peekable();
    let mut previous = None;
    let mut content = String::new();
    while let Some(ch) = chars.next() {
        let internal_ascii_punctuation = matches!(ch, ',' | '.' | '!' | '?')
            && previous.is_some_and(|c: char| c.is_ascii_alphanumeric())
            && chars.peek().is_some_and(char::is_ascii_alphanumeric);
        if internal_ascii_punctuation || !(ch.is_whitespace() || "、。！？．，,.!?".contains(ch))
        {
            content.push(ch);
        }
        previous = Some(ch);
    }
    content
}

#[cfg(test)]
mod tests {
    use super::content;

    #[test]
    fn accepts_punctuation_and_line_breaks_but_preserves_words_and_internal_dots() {
        assert_eq!(
            content("今日は晴れです明日も晴れです"),
            content("今日は晴れです。\n明日も晴れです。")
        );
        assert_ne!(content("明日"), content("明後日"));
        assert_ne!(content("1.23"), content("123"));
        assert_ne!(content("config.toml"), content("configtoml"));
    }
}
