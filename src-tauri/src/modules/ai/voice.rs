use std::collections::HashMap;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};
use terax_ai::wire::{KEYRING_SERVICE, PROVIDERS};
use terax_state::{settings::SttProvider, settings_store::SettingsStore};

use crate::modules::{net, secrets, stream_admission};

#[cfg(target_os = "macos")]
mod apple;

const MAX_AUDIO_BYTES: usize = 8 * 1024 * 1024;
const DEFAULT_GROQ_MODEL: &str = "whisper-large-v3-turbo";
const DEFAULT_LOOPBACK: &str = "http://127.0.0.1:8080";

#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    provider: SttProvider,
    /// Why nobody can listen now, in words for the person.
    problem: Option<String>,
}

fn key_account(provider: SttProvider) -> Option<&'static str> {
    let id = match provider {
        SttProvider::Openai => "openai",
        SttProvider::Groq => "groq",
        SttProvider::Whispercpp | SttProvider::Apple => return None,
    };
    PROVIDERS
        .iter()
        .find(|item| item.id == id)
        .map(|item| item.keyring_account)
}

async fn read_key(app: AppHandle, account: &str) -> Result<Option<String>, String> {
    secrets::secrets_get(app, KEYRING_SERVICE.into(), account.into())
        .await
        .map(|value| value.filter(|key| !key.is_empty()))
}

fn require_main(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Voice input belongs to the main window".into());
    }
    Ok(())
}

/// Whether this computer can write what is said without any service. `ask` may
/// show the question of the system, so only a start by the person sets it.
async fn on_device(ask: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return tauri::async_runtime::spawn_blocking(move || apple::ready(ask))
        .await
        .map_err(|error| error.to_string())?;
    #[cfg(not(target_os = "macos"))]
    {
        let _ = ask;
        Err("This voice service needs a Mac.".into())
    }
}

/// Who listens: the service the person chose. Without its key a Mac does it
/// itself, so nothing goes to a service that nobody set up.
fn listener(
    chosen: SttProvider,
    has_key: bool,
    device: impl FnOnce() -> Result<(), String>,
) -> VoiceStatus {
    if chosen == SttProvider::Apple {
        return VoiceStatus {
            provider: chosen,
            problem: device().err(),
        };
    }
    if key_account(chosen).is_none() || has_key {
        return VoiceStatus {
            provider: chosen,
            problem: None,
        };
    }
    match device() {
        Ok(()) => VoiceStatus {
            provider: SttProvider::Apple,
            problem: None,
        },
        Err(problem) => VoiceStatus {
            provider: chosen,
            problem: Some(if cfg!(target_os = "macos") {
                problem
            } else {
                "Voice needs an API key.".into()
            }),
        },
    }
}

async fn status(app: &AppHandle, ask: bool) -> Result<VoiceStatus, String> {
    let chosen = app
        .state::<SettingsStore>()
        .read_settings(|settings| settings.stt_provider);
    let has_key = match key_account(chosen) {
        Some(account) => read_key(app.clone(), account).await?.is_some(),
        None => false,
    };
    let device = if chosen == SttProvider::Apple || (key_account(chosen).is_some() && !has_key) {
        on_device(ask).await
    } else {
        Ok(())
    };
    Ok(listener(chosen, has_key, || device))
}

/// Asked when the person starts to speak.
#[tauri::command]
#[specta::specta]
pub async fn ai_voice_status(window: WebviewWindow, app: AppHandle) -> Result<VoiceStatus, String> {
    require_main(&window)?;
    status(&app, true).await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_transcribe_voice(
    window: WebviewWindow,
    app: AppHandle,
    provider: SttProvider,
    mime: String,
    audio_base64: String,
) -> Result<String, String> {
    require_main(&window)?;
    let (groq_model, whisper_url) = app.state::<SettingsStore>().read_settings(|settings| {
        (
            settings.groq_stt_model.clone(),
            settings.whispercpp_base_url.clone(),
        )
    });
    // Speech never goes to a service other than the one named at the start.
    if provider != status(&app, false).await?.provider {
        return Err("The voice service was changed.".into());
    }
    let local = provider == SttProvider::Whispercpp;
    let (filename, content_type) = audio_format(&mime, local)?;
    let audio = decode_audio(&audio_base64)?;
    drop(audio_base64);
    #[cfg(target_os = "macos")]
    if provider == SttProvider::Apple {
        let (rate, samples) = pcm(&audio)?;
        return tauri::async_runtime::spawn_blocking(move || apple::transcribe(rate, &samples))
            .await
            .map_err(|error| error.to_string())?;
    }
    let (url, model, timeout) = match provider {
        SttProvider::Openai => (
            "https://api.openai.com/v1/audio/transcriptions".into(),
            Some("whisper-1"),
            Duration::from_secs(120),
        ),
        SttProvider::Groq => (
            "https://api.groq.com/openai/v1/audio/transcriptions".into(),
            Some(groq_model_name(&groq_model)?),
            Duration::from_secs(30),
        ),
        SttProvider::Whispercpp => (
            whisper_endpoint(&whisper_url)?,
            None,
            Duration::from_secs(180),
        ),
        SttProvider::Apple => return Err("This voice service needs a Mac.".into()),
    };
    let boundary = format!("terax-{:016x}", stream_admission::os_token()?);
    let body = multipart(&boundary, filename, content_type, model, &audio);
    let mut headers = HashMap::from([(
        "content-type".into(),
        format!("multipart/form-data; boundary={boundary}"),
    )]);
    if let Some(account) = key_account(provider) {
        let key = read_key(app, account)
            .await?
            .ok_or("Voice provider API key is not configured")?;
        headers.insert("authorization".into(), format!("Bearer {key}"));
    }
    net::voice_request(&url, local, headers, body.into(), timeout).await
}

fn decode_audio(encoded: &str) -> Result<Vec<u8>, String> {
    if encoded.is_empty() || encoded.len() > MAX_AUDIO_BYTES.div_ceil(3) * 4 {
        return Err("Voice recording is empty or exceeds the size limit".into());
    }
    let decoded = STANDARD
        .decode(encoded)
        .map_err(|_| "Invalid voice recording data")?;
    if decoded.is_empty() || decoded.len() > MAX_AUDIO_BYTES {
        return Err("Voice recording is empty or exceeds the size limit".into());
    }
    Ok(decoded)
}

/// The samples of the WAV files the recorder makes: 16 bits, one channel.
#[cfg(any(target_os = "macos", test))]
fn pcm(wav: &[u8]) -> Result<(u32, Vec<i16>), String> {
    let ours = wav.len() > 44
        && wav.starts_with(b"RIFF")
        && &wav[8..16] == b"WAVEfmt "
        && wav[20..24] == [1, 0, 1, 0]
        && wav[34..36] == [16, 0]
        && &wav[36..40] == b"data";
    if !ours {
        return Err("Unsupported voice recording format".into());
    }
    let rate = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]);
    let samples = wav[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair))
        .collect();
    Ok((rate, samples))
}

fn audio_format(mime: &str, local: bool) -> Result<(&'static str, &'static str), String> {
    match (local, mime.split(';').next().unwrap_or_default()) {
        (_, "audio/wav") => Ok(("audio.wav", "audio/wav")),
        (false, "audio/webm") => Ok(("audio.webm", "audio/webm")),
        (false, "audio/ogg") => Ok(("audio.ogg", "audio/ogg")),
        (false, "audio/mp4") => Ok(("audio.m4a", "audio/mp4")),
        _ => Err("Unsupported voice recording format".into()),
    }
}

fn groq_model_name(model: &str) -> Result<&str, String> {
    let model = if model.is_empty() {
        DEFAULT_GROQ_MODEL
    } else {
        model
    };
    if model.len() > 128
        || !model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err("Invalid Groq voice model".into());
    }
    Ok(model)
}

fn whisper_endpoint(base: &str) -> Result<String, String> {
    let base = base.trim();
    let base = if base.is_empty() {
        DEFAULT_LOOPBACK
    } else {
        base
    };
    let mut url = reqwest::Url::parse(base).map_err(|_| "Invalid Whisper.cpp URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("Invalid Whisper.cpp URL".into());
    }
    net::voice_loopback_addresses(url.host_str().ok_or("Invalid Whisper.cpp URL")?)?;
    let path = format!("{}/inference", url.path().trim_end_matches('/'));
    url.set_path(&path);
    Ok(url.into())
}

fn multipart(
    boundary: &str,
    filename: &str,
    mime: &str,
    model: Option<&str>,
    audio: &[u8],
) -> Vec<u8> {
    let mut body = Vec::with_capacity(audio.len() + 512);
    body.extend_from_slice(format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
    ).as_bytes());
    body.extend_from_slice(audio);
    if let Some(model) = model {
        body.extend_from_slice(
            format!(
                "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{model}"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(format!(
        "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\ntext\r\n--{boundary}--\r\n"
    ).as_bytes());
    body
}

#[cfg(test)]
#[path = "tests/voice.rs"]
mod tests;
