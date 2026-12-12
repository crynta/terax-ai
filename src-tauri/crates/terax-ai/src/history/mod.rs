//! The on-disk conversation envelope. Parts stay open so provider metadata and
//! fields introduced by newer UI SDK versions survive a read/write cycle.

use serde::{Deserialize, Serialize};
use serde_json::Value;

const VERSION: u64 = 2;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Conversation {
    version: u64,
    pub messages: Vec<Value>,
}

impl Conversation {
    pub fn new(messages: Vec<Value>) -> Self {
        Self {
            version: VERSION,
            messages,
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<(Self, Format), DecodeError> {
        if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'[') {
            let messages = serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
            return Ok((Self::new(messages), Format::UiMessages));
        }

        check_version(bytes)?;
        let conversation = serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
        Ok((conversation, Format::Versioned))
    }

    pub fn encode(&self) -> Result<Vec<u8>, DecodeError> {
        if self.version != VERSION {
            return Err(DecodeError::Version(self.version));
        }
        serde_json::to_vec(self).map_err(DecodeError::Json)
    }
}

/// Recognize the exact header written by `Conversation::encode`.
pub fn has_current_prefix(bytes: &[u8]) -> bool {
    bytes.starts_with(br#"{"version":2,"messages":["#)
}

/// Validate an envelope without allocating any message objects.
pub fn validate_versioned(bytes: &[u8]) -> Result<(), DecodeError> {
    check_version(bytes)?;
    #[derive(Deserialize)]
    struct Envelope {
        #[serde(rename = "messages")]
        _messages: Vec<serde::de::IgnoredAny>,
    }
    serde_json::from_slice::<Envelope>(bytes)
        .map(|_| ())
        .map_err(DecodeError::Json)
}

fn check_version(bytes: &[u8]) -> Result<(), DecodeError> {
    // Probe the discriminant before interpreting the payload. An unknown
    // version may have an entirely different schema and must be preserved.
    #[derive(Deserialize)]
    struct Header {
        version: u64,
    }
    let header: Header = serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
    if header.version != VERSION {
        return Err(DecodeError::Version(header.version));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    UiMessages,
    Versioned,
}

#[derive(Debug)]
pub enum DecodeError {
    Json(serde_json::Error),
    Version(u64),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(error) => write!(f, "invalid conversation JSON: {error}"),
            Self::Version(version) => write!(f, "unsupported conversation version {version}"),
        }
    }
}

impl std::error::Error for DecodeError {}

pub fn derive_title(messages: &[Value]) -> String {
    for message in messages.iter().filter(|message| message["role"] == "user") {
        for part in message["parts"].as_array().into_iter().flatten() {
            if part["type"] != "text" {
                continue;
            }
            let mut text = part["text"].as_str().unwrap_or_default().to_owned();
            for (start, end) in [
                ("<terminal-context", "</terminal-context>"),
                ("<selection", "</selection>"),
                ("<file", "</file>"),
            ] {
                let mut offset = 0;
                while let Some(open) = text[offset..].find(start).map(|i| offset + i) {
                    let Some(close) = text[open..].find(end).map(|i| open + i + end.len()) else {
                        break;
                    };
                    let whitespace = text[close..].len() - text[close..].trim_start().len();
                    text.replace_range(open..close + whitespace, "");
                    offset = open;
                }
            }
            if let Some(first) = text.trim().lines().next() {
                let first = first.trim();
                let mut length = 0;
                for (index, character) in first.char_indices() {
                    length += character.len_utf16();
                    if length > 40 {
                        return format!("{}…", &first[..index]);
                    }
                }
                return first.to_owned();
            }
        }
    }
    "New chat".into()
}

#[cfg(test)]
mod tests;
