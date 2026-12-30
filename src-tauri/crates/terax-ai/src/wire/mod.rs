//! Model catalogue and pure codecs for the assistant's guarded HTTP transport.
mod catalogue;
mod request;
mod sse;
mod stream;

pub use catalogue::{
    BedrockProfile, CustomEndpoint, DEFAULT_MODEL_ID, KEYRING_SERVICE, MODELS, ModelCapabilities,
    ModelInfo, ModelPricing, ModelSettings, ModelTarget, PROVIDERS, ProviderInfo, is_built_in_host,
    resolve_completion_model, resolve_model,
};
pub use request::{HttpRequest, StepRequest, encode};
pub use stream::Decoder;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Protocol {
    Anthropic,
    Responses,
    Chat,
    Gemini,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WireError(pub String);

impl std::fmt::Display for WireError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for WireError {}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_input_tokens: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum WireEvent {
    TextDelta(String),
    ReasoningDelta {
        text: String,
        metadata: Option<Value>,
    },
    ToolCallStart {
        id: String,
        name: String,
    },
    ToolCallDelta {
        id: String,
        delta: String,
    },
    ToolCallReady {
        id: String,
        name: String,
        input: Value,
    },
    Usage(Usage),
    Finish {
        reason: String,
        response_id: Option<String>,
    },
    Error(String),
}

#[cfg(test)]
mod tests;
