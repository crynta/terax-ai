//! Model, context fill and account limits, as providers write them into their
//! own session files. Numbers and names only, never message text.
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FoundContext {
    pub(super) tokens: u64,
    /// Null when the provider's file does not say it.
    pub(super) window: Option<u64>,
}

impl FoundContext {
    /// To the nearest thousand, so an answer that moves the count by less than
    /// a meter shows leaves the value equal and nothing is sent for it.
    pub(super) fn new(tokens: u64, window: Option<u64>) -> Self {
        Self {
            tokens: tokens.saturating_add(500) / 1000 * 1000,
            window: window.filter(|n| *n > 0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FoundLimits {
    pub(super) provider: String,
    /// The provider's name for this limit. `codex` is the account's main one.
    pub(super) id: String,
    /// When the provider wrote it, to the minute.
    pub(super) at: i64,
    pub(super) windows: Vec<FoundWindow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FoundWindow {
    pub(super) minutes: u64,
    /// Whole and finite. Declared as an integer so TypeScript reads `number`.
    #[specta(type = u32)]
    pub(super) used_percent: f64,
    /// In the past once the window has started again. The share is then that
    /// of the one before.
    pub(super) resets_at: Option<i64>,
}

const WEEK_MS: i64 = 7 * 86_400_000;

impl FoundWindow {
    /// Without a reset time a window is over after its own length at the latest.
    pub(super) fn expires(&self, at: i64) -> i64 {
        self.resets_at.unwrap_or_else(|| {
            let length = i64::try_from(self.minutes).unwrap_or(i64::MAX);
            at.saturating_add(length.saturating_mul(60_000))
        })
    }

    /// What to say about a window that was last measured `at`. One that has
    /// started again since keeps its place for a week, with the time it did:
    /// nobody has said how much of the new one is used.
    pub(super) fn known(&self, at: i64, now: i64) -> Option<Self> {
        let until = self.expires(at);
        (until.saturating_add(WEEK_MS) > now).then(|| Self {
            resets_at: if until > now {
                self.resets_at
            } else {
                Some(until)
            },
            ..self.clone()
        })
    }
}

/// A model or effort name from a file another program writes.
pub(super) fn label(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
}
