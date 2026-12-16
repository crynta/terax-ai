use std::collections::HashMap;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};
use terax_ai::wire::{KEYRING_SERVICE, PROVIDERS};
use terax_state::{settings::SttProvider, settings_store::SettingsStore};

use crate::modules::{net, secrets, stream_admission};

const MAX_AUDIO_BYTES: usize = 8 * 1024 * 1024;
const DEFAULT_GROQ_MODEL: &str = "whisper-large-v3-turbo";
const DEFAULT_LOOPBACK: &str = "http://127.0.0.1:8080";

#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    provider: SttProvider,
    available: bool,
}

fn key_account(provider: SttProvider) -> Option<&'static str> {
    let id = match provider {
        SttProvider::Openai => "openai",
        SttProvider::Groq => "groq",
        SttProvider::Whispercpp => return None,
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

#[tauri::command]
#[specta::specta]
pub async fn ai_voice_status(window: WebviewWindow, app: AppHandle) -> Result<VoiceStatus, String> {
    require_main(&window)?;
    let provider = app
        .state::<SettingsStore>()
        .read_settings(|settings| settings.stt_provider);
    let available = match key_account(provider) {
        Some(account) => read_key(app, account).await?.is_some(),
        None => true,
    };
    Ok(VoiceStatus {
        provider,
        available,
    })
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
    let (configured, groq_model, whisper_url) =
        app.state::<SettingsStore>().read_settings(|settings| {
            (
                settings.stt_provider,
                settings.groq_stt_model.clone(),
                settings.whispercpp_base_url.clone(),
            )
        });
    if provider != configured {
        return Err("Voice provider changed while recording. Start a new recording.".into());
    }
    let local = provider == SttProvider::Whispercpp;
    let (filename, content_type) = audio_format(&mime, local)?;
    let audio = decode_audio(&audio_base64)?;
    drop(audio_base64);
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
