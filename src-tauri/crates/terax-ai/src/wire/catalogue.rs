use serde::{Deserialize, Serialize};

use super::{Protocol, WireError};

pub const DEFAULT_MODEL_ID: &str = "gpt-5.4-mini";
pub const KEYRING_SERVICE: &str = "terax-ai";

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub keyring_account: &'static str,
    pub key_prefix: Option<&'static str>,
    pub console_url: &'static str,
    pub key_optional: bool,
}

pub const PROVIDERS: &[ProviderInfo] = &[
    ProviderInfo {
        id: "openai",
        label: "OpenAI",
        keyring_account: "openai-api-key",
        console_url: "https://platform.openai.com/api-keys",
        key_prefix: Some("sk-"),
        key_optional: false,
    },
    ProviderInfo {
        id: "anthropic",
        label: "Anthropic",
        keyring_account: "anthropic-api-key",
        console_url: "https://console.anthropic.com/settings/keys",
        key_prefix: Some("sk-ant-"),
        key_optional: false,
    },
    ProviderInfo {
        id: "google",
        label: "Google",
        keyring_account: "google-api-key",
        console_url: "https://aistudio.google.com/apikey",
        key_prefix: None,
        key_optional: false,
    },
    ProviderInfo {
        id: "xai",
        label: "xAI",
        keyring_account: "xai-api-key",
        console_url: "https://console.x.ai/",
        key_prefix: Some("xai-"),
        key_optional: false,
    },
    ProviderInfo {
        id: "cerebras",
        label: "Cerebras",
        keyring_account: "cerebras-api-key",
        console_url: "https://cloud.cerebras.ai/",
        key_prefix: Some("csk-"),
        key_optional: false,
    },
    ProviderInfo {
        id: "groq",
        label: "Groq",
        keyring_account: "groq-api-key",
        console_url: "https://console.groq.com/keys",
        key_prefix: Some("gsk_"),
        key_optional: false,
    },
    ProviderInfo {
        id: "deepseek",
        label: "DeepSeek",
        keyring_account: "deepseek-api-key",
        console_url: "https://platform.deepseek.com/api_keys",
        key_prefix: Some("sk-"),
        key_optional: false,
    },
    ProviderInfo {
        id: "mistral",
        label: "Mistral",
        keyring_account: "mistral-api-key",
        console_url: "https://console.mistral.ai/api-keys/",
        key_prefix: None,
        key_optional: false,
    },
    ProviderInfo {
        id: "openrouter",
        label: "OpenRouter",
        keyring_account: "openrouter-api-key",
        console_url: "https://openrouter.ai/keys",
        key_prefix: Some("sk-or-"),
        key_optional: false,
    },
    ProviderInfo {
        id: "openai-compatible",
        label: "OpenAI Compatible",
        keyring_account: "openai-compatible-api-key",
        console_url: "https://platform.openai.com/docs/api-reference",
        key_prefix: None,
        key_optional: true,
    },
    ProviderInfo {
        id: "lmstudio",
        label: "LM Studio",
        keyring_account: "",
        console_url: "https://lmstudio.ai/docs/basics/server",
        key_prefix: None,
        key_optional: false,
    },
    ProviderInfo {
        id: "mlx",
        label: "MLX",
        keyring_account: "",
        console_url: "https://github.com/ml-explore/mlx-lm/blob/main/mlx_lm/SERVER.md",
        key_prefix: None,
        key_optional: false,
    },
    ProviderInfo {
        id: "ollama",
        label: "Ollama",
        keyring_account: "",
        console_url: "https://ollama.com/download",
        key_prefix: None,
        key_optional: false,
    },
];

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: &'static str,
    pub provider: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub description: &'static str,
    pub capabilities: ModelCapabilities,
    pub tags: &'static [&'static str],
    pub supports_temperature: bool,
    pub context_limit: u64,
    pub pricing: Option<ModelPricing>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ModelCapabilities {
    pub intelligence: u8,
    pub speed: u8,
    pub cost: u8,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPricing {
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
}

pub const MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "gpt-6.3-astra",
        provider: "openai",
        label: "GPT-6.3 Astra",
        hint: "Flagship",
        description: "Complex code changes and long-running tasks.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 3,
            cost: 1,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_050_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 8.0,
            output: 40.0,
            cache_read: Some(0.4),
        }),
    },
    ModelInfo {
        id: "gpt-6.2-sol",
        provider: "openai",
        label: "GPT-6.2 Sol",
        hint: "Balanced",
        description: "Everyday coding, debugging and tool use.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 4,
            cost: 3,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_050_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 2.0,
            output: 10.0,
            cache_read: Some(0.1),
        }),
    },
    ModelInfo {
        id: "gpt-6.1-terra",
        provider: "openai",
        label: "GPT-6.1 Terra",
        hint: "Fast",
        description: "Fast visual reasoning and code review.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 4,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_050_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 1.0,
            output: 5.0,
            cache_read: Some(0.05),
        }),
    },
    ModelInfo {
        id: "gpt-6-luna",
        provider: "openai",
        label: "GPT-6 Luna",
        hint: "Efficient",
        description: "Short completions and high-volume tasks.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 5,
            cost: 5,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_050_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 0.1,
            output: 0.5,
            cache_read: Some(0.01),
        }),
    },
    ModelInfo {
        id: "gpt-6.2-astra",
        provider: "openai",
        label: "GPT-6.2 Astra",
        hint: "Reasoning",
        description: "Complex debugging and multi-step coding.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 3,
            cost: 1,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_050_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 8.0,
            output: 40.0,
            cache_read: Some(0.4),
        }),
    },
    ModelInfo {
        id: "gpt-6-astra",
        provider: "openai",
        label: "GPT-6 Astra",
        hint: "Reasoning",
        description: "Long-context reasoning and code generation.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 4,
            cost: 1,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_050_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 10.0,
            output: 50.0,
            cache_read: Some(1.0),
        }),
    },
    ModelInfo {
        id: "gpt-5.6",
        provider: "openai",
        label: "GPT-5.6 Sol",
        hint: "Reasoning",
        description: "Reasoning and tool use for complex tasks.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 4,
            cost: 1,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_050_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 5.0,
            output: 30.0,
            cache_read: Some(0.5),
        }),
    },
    ModelInfo {
        id: "gpt-5.6-terra",
        provider: "openai",
        label: "GPT-5.6 Terra",
        hint: "Balanced",
        description: "Strong intelligence with lower cost and latency.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 4,
            cost: 2,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_050_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 2.0,
            output: 12.0,
            cache_read: Some(0.2),
        }),
    },
    ModelInfo {
        id: "gpt-5.6-luna",
        provider: "openai",
        label: "GPT-5.6 Luna",
        hint: "Fast",
        description: "Fast, affordable reasoning for high-volume work.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 3,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_050_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 0.2,
            output: 1.2,
            cache_read: Some(0.02),
        }),
    },
    ModelInfo {
        id: "gpt-5.5",
        provider: "openai",
        label: "GPT-5.5",
        hint: "Reasoning",
        description: "Reasoning and code generation.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 3,
            cost: 1,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_050_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 5.0,
            output: 30.0,
            cache_read: Some(0.5),
        }),
    },
    ModelInfo {
        id: "gpt-5.5-pro",
        provider: "openai",
        label: "GPT-5.5 Pro",
        hint: "Max",
        description: "Highest-accuracy version for the hardest professional and agentic tasks.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 2,
            cost: 1,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_050_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 30.0,
            output: 180.0,
            cache_read: None,
        }),
    },
    ModelInfo {
        id: "gpt-5.4-mini",
        provider: "openai",
        label: "GPT-5.4 mini",
        hint: "Fast",
        description: "Snappy default at low cost.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 4,
            cost: 4,
        },
        tags: &["vision", "tools"],
        context_limit: 400_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 0.75,
            output: 4.5,
            cache_read: Some(0.075),
        }),
    },
    ModelInfo {
        id: "gpt-5.4-nano",
        provider: "openai",
        label: "GPT-5.4 nano",
        hint: "Fastest",
        description: "Tiny and instant — great for autocomplete.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 5,
            cost: 5,
        },
        tags: &["tools"],
        context_limit: 400_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 0.2,
            output: 1.25,
            cache_read: Some(0.02),
        }),
    },
    ModelInfo {
        id: "gpt-5.3-codex",
        provider: "openai",
        label: "GPT-5.3 Codex",
        hint: "Coding",
        description: "Tuned for code and tool use.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 4,
            cost: 3,
        },
        tags: &["tools", "coding"],
        context_limit: 400_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 1.75,
            output: 14.0,
            cache_read: Some(0.175),
        }),
    },
    ModelInfo {
        id: "gpt-4.1-mini",
        provider: "openai",
        label: "GPT-4.1 mini",
        hint: "Cheap",
        description: "Ultra-cheap workhorse for bulk tasks.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 4,
            cost: 5,
        },
        tags: &["vision", "tools"],
        context_limit: 1_047_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.4,
            output: 1.6,
            cache_read: Some(0.1),
        }),
    },
    ModelInfo {
        id: "claude-fable-5-2",
        provider: "anthropic",
        label: "Claude Fable 5.2",
        hint: "Reasoning",
        description: "Difficult reasoning and long-running tasks.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 3,
            cost: 1,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 8.0,
            output: 40.0,
            cache_read: Some(0.2),
        }),
    },
    ModelInfo {
        id: "claude-opus-5-5",
        provider: "anthropic",
        label: "Claude Opus 5.5",
        hint: "Coding",
        description: "Multi-file changes and long coding sessions.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 3,
            cost: 2,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 4.0,
            output: 20.0,
            cache_read: Some(0.2),
        }),
    },
    ModelInfo {
        id: "claude-sonnet-5-5",
        provider: "anthropic",
        label: "Claude Sonnet 5.5",
        hint: "Balanced",
        description: "Fast coding, analysis and tool use.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 4,
            cost: 3,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 2.0,
            output: 10.0,
            cache_read: Some(0.1),
        }),
    },
    ModelInfo {
        id: "claude-haiku-5-5",
        provider: "anthropic",
        label: "Claude Haiku 5.5",
        hint: "Fast",
        description: "Quick edits and short completions.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 5,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 0.1,
            output: 0.5,
            cache_read: Some(0.01),
        }),
    },
    ModelInfo {
        id: "claude-fable-5",
        provider: "anthropic",
        label: "Claude Fable 5",
        hint: "Reasoning",
        description: "Extended reasoning for complex tasks.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 2,
            cost: 1,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 10.0,
            output: 50.0,
            cache_read: Some(1.0),
        }),
    },
    ModelInfo {
        id: "claude-sonnet-5",
        provider: "anthropic",
        label: "Claude Sonnet 5",
        hint: "Balanced",
        description: "General-purpose coding and analysis.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 4,
            cost: 3,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 2.0,
            output: 10.0,
            cache_read: Some(0.2),
        }),
    },
    ModelInfo {
        id: "claude-opus-4-8",
        provider: "anthropic",
        label: "Claude Opus 4.8",
        hint: "Coding",
        description: "Complex reasoning and multi-step coding.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 2,
            cost: 1,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 5.0,
            output: 25.0,
            cache_read: Some(0.5),
        }),
    },
    ModelInfo {
        id: "claude-opus-4-7",
        provider: "anthropic",
        label: "Claude Opus 4.7",
        hint: "Previous",
        description: "Previous-gen flagship for long reasoning.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 2,
            cost: 1,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: false,
        pricing: Some(ModelPricing {
            input: 5.0,
            output: 25.0,
            cache_read: Some(0.5),
        }),
    },
    ModelInfo {
        id: "claude-sonnet-4-6",
        provider: "anthropic",
        label: "Claude Sonnet 4.6",
        hint: "Balanced",
        description: "Sweet spot of quality and speed.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 4,
            cost: 3,
        },
        tags: &["vision", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 3.0,
            output: 15.0,
            cache_read: Some(0.3),
        }),
    },
    ModelInfo {
        id: "claude-haiku-4-5",
        provider: "anthropic",
        label: "Claude Haiku 4.5",
        hint: "Fast",
        description: "Quick, cheap, multimodal.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 5,
            cost: 4,
        },
        tags: &["vision", "tools"],
        context_limit: 200_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 1.0,
            output: 5.0,
            cache_read: Some(0.1),
        }),
    },
    ModelInfo {
        id: "claude-opus-4-6",
        provider: "anthropic",
        label: "Claude Opus 4.6",
        hint: "Legacy",
        description: "Previous-gen Opus.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 2,
            cost: 1,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 5.0,
            output: 25.0,
            cache_read: Some(0.5),
        }),
    },
    ModelInfo {
        id: "gemini-4-neon",
        provider: "google",
        label: "Gemini 4 Neon",
        hint: "Fast",
        description: "Multimodal coding and multi-step reasoning.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 4,
            cost: 2,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 3.0,
            output: 15.0,
            cache_read: Some(0.15),
        }),
    },
    ModelInfo {
        id: "gemini-4-hydrogen",
        provider: "google",
        label: "Gemini 4 Hydrogen",
        hint: "Balanced",
        description: "Everyday coding and multimodal reasoning.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 3,
            cost: 3,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 1.5,
            output: 7.5,
            cache_read: Some(0.075),
        }),
    },
    ModelInfo {
        id: "gemini-4-carbon",
        provider: "google",
        label: "Gemini 4 Carbon",
        hint: "Flagship",
        description: "Complex reasoning and software engineering.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 3,
            cost: 2,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 4.0,
            output: 20.0,
            cache_read: Some(0.2),
        }),
    },
    ModelInfo {
        id: "gemini-4-argon",
        provider: "google",
        label: "Gemini 4 Argon",
        hint: "Legacy",
        description: "Efficient Gemini 4 frontier reasoning model.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 4,
            cost: 2,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 4.0,
            output: 20.0,
            cache_read: Some(0.2),
        }),
    },
    ModelInfo {
        id: "gemini-3.8-flash",
        provider: "google",
        label: "Gemini 3.8 Flash",
        hint: "Fast",
        description: "Latest Gemini flash model with great speed and quality.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 4,
        },
        tags: &["vision", "tools", "coding", "reasoning"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.75,
            output: 3.75,
            cache_read: Some(0.075),
        }),
    },
    ModelInfo {
        id: "gemini-3.6-flash",
        provider: "google",
        label: "Gemini 3.6 Flash",
        hint: "Fast",
        description: "Fast Google multimodal model with great intelligence level.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 4,
        },
        tags: &["vision", "tools", "coding", "reasoning"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.75,
            output: 3.75,
            cache_read: Some(0.075),
        }),
    },
    ModelInfo {
        id: "gemini-3.5-flash-lite",
        provider: "google",
        label: "Gemini 3.5 Flash-Lite",
        hint: "Lite",
        description: "Fast, cheap, and lightweight multimodal model.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 5,
            cost: 5,
        },
        tags: &["vision", "tools"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.3,
            output: 2.5,
            cache_read: Some(0.03),
        }),
    },
    ModelInfo {
        id: "gemini-3.5-flash",
        provider: "google",
        label: "Gemini 3.5 Flash",
        hint: "Legacy",
        description: "High-intelligence, extremely fast multimodal model.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 4,
        },
        tags: &["vision", "tools", "coding"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.75,
            output: 3.75,
            cache_read: Some(0.075),
        }),
    },
    ModelInfo {
        id: "gemini-3.1-flash-lite",
        provider: "google",
        label: "Gemini 3.1 Flash-Lite",
        hint: "Lite",
        description: "Extremely fast, cheap, and lightweight multimodal model.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 5,
            cost: 5,
        },
        tags: &["vision", "tools"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.25,
            output: 1.5,
            cache_read: Some(0.025),
        }),
    },
    ModelInfo {
        id: "gemini-3.1-pro-preview",
        provider: "google",
        label: "Gemini 3.1 Pro",
        hint: "Preview",
        description: "Strong reasoning, 1M context.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 3,
            cost: 2,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 2.0,
            output: 12.0,
            cache_read: Some(0.2),
        }),
    },
    ModelInfo {
        id: "gemini-3-flash-preview",
        provider: "google",
        label: "Gemini 3 Flash",
        hint: "Preview",
        description: "Fast multimodal, 1M context.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 4,
        },
        tags: &["vision", "tools"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.5,
            output: 3.0,
            cache_read: Some(0.05),
        }),
    },
    ModelInfo {
        id: "gemini-2.5-pro",
        provider: "google",
        label: "Gemini 2.5 Pro",
        hint: "Legacy",
        description: "Production-stable Gemini.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 3,
            cost: 3,
        },
        tags: &["vision", "tools", "coding"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.75,
            output: 3.75,
            cache_read: Some(0.075),
        }),
    },
    ModelInfo {
        id: "gemini-2.5-flash",
        provider: "google",
        label: "Gemini 2.5 Flash",
        hint: "Legacy",
        description: "Bulk throughput at low cost.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 5,
            cost: 5,
        },
        tags: &["vision", "tools"],
        context_limit: 1_048_576,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.3,
            output: 2.5,
            cache_read: Some(0.03),
        }),
    },
    ModelInfo {
        id: "gemma-4-31b-it",
        provider: "google",
        label: "Gemma 4 31B",
        hint: "Heavy",
        description: "State-of-The-Art Google open model with great intelligence.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 2,
            cost: 5,
        },
        tags: &["vision", "tools", "coding", "reasoning"],
        context_limit: 262_144,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.0,
            output: 0.0,
            cache_read: Some(0.0),
        }),
    },
    ModelInfo {
        id: "gemma-4-26b-a4b-it",
        provider: "google",
        label: "Gemma 4 26B",
        hint: "Balanced",
        description: "A lighter Gemma model with fast responses mixed with raw intelligence.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 4,
            cost: 5,
        },
        tags: &["vision", "tools", "coding", "reasoning"],
        context_limit: 262_144,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.0,
            output: 0.0,
            cache_read: Some(0.0),
        }),
    },
    ModelInfo {
        id: "grok-4.7",
        provider: "xai",
        label: "Grok 4.7",
        hint: "Flagship",
        description: "Coding and reasoning with images and tools.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 4,
            cost: 3,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 500_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 2.0,
            output: 6.0,
            cache_read: Some(0.5),
        }),
    },
    ModelInfo {
        id: "grok-4.5",
        provider: "xai",
        label: "Grok 4.5",
        hint: "Coding",
        description: "Code generation and tool use.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 4,
            cost: 2,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 500_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 2.0,
            output: 6.0,
            cache_read: Some(0.3),
        }),
    },
    ModelInfo {
        id: "grok-4.20-reasoning",
        provider: "xai",
        label: "Grok 4.20 Reasoning",
        hint: "Reasoning",
        description: "Frontier reasoning with extended thinking.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 2,
            cost: 2,
        },
        tags: &["reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 1.25,
            output: 2.5,
            cache_read: Some(0.2),
        }),
    },
    ModelInfo {
        id: "grok-4.20-non-reasoning",
        provider: "xai",
        label: "Grok 4.20",
        hint: "Fast",
        description: "Fast tier for chat and tools.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 4,
            cost: 3,
        },
        tags: &["tools"],
        context_limit: 1_000_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 1.25,
            output: 2.5,
            cache_read: Some(0.2),
        }),
    },
    ModelInfo {
        id: "grok-4-fast-reasoning",
        provider: "xai",
        label: "Grok 4 Fast",
        hint: "Legacy",
        description: "Cheaper Grok 4 with vision and reasoning.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 4,
            cost: 4,
        },
        tags: &["vision", "reasoning", "tools"],
        context_limit: 1_000_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 1.25,
            output: 2.5,
            cache_read: Some(0.2),
        }),
    },
    ModelInfo {
        id: "grok-4.3",
        provider: "xai",
        label: "Grok 4.3",
        hint: "Balanced",
        description: "Tool use with a 1M-token context window.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 4,
            cost: 2,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 1.25,
            output: 2.5,
            cache_read: Some(0.2),
        }),
    },
    ModelInfo {
        id: "grok-build-0.1",
        provider: "xai",
        label: "Grok Build 0.1",
        hint: "Legacy",
        description: "Specialized fast coding model for agentic workflows (powers Grok Build CLI).",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 4,
        },
        tags: &["tools", "coding"],
        context_limit: 256_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 1.0,
            output: 2.0,
            cache_read: None,
        }),
    },
    ModelInfo {
        id: "deepseek-v4-pro",
        provider: "deepseek",
        label: "DeepSeek V4 Pro",
        hint: "Best",
        description: "Strong open-weight code model.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 3,
            cost: 4,
        },
        tags: &["reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.66,
            output: 1.98,
            cache_read: Some(0.022),
        }),
    },
    ModelInfo {
        id: "deepseek-flash",
        provider: "deepseek",
        label: "DeepSeek V4.1 Flash",
        hint: "Fast",
        description: "Fast coding and image analysis.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 5,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.15,
            output: 0.6,
            cache_read: Some(0.003),
        }),
    },
    ModelInfo {
        id: "deepseek-reasoner",
        provider: "deepseek",
        label: "DeepSeek Reasoner",
        hint: "Legacy",
        description: "Chain-of-thought at open-weight prices.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 2,
            cost: 4,
        },
        tags: &["reasoning", "coding"],
        context_limit: 128_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.55,
            output: 2.19,
            cache_read: Some(0.14),
        }),
    },
    ModelInfo {
        id: "mistral-large-4-0",
        provider: "mistral",
        label: "Mistral Large 4",
        hint: "Reasoning",
        description: "Large codebases and visual reasoning.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 3,
            cost: 4,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 1_000_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.7,
            output: 2.1,
            cache_read: Some(0.07),
        }),
    },
    ModelInfo {
        id: "mistral-small-latest",
        provider: "mistral",
        label: "Mistral Small 4",
        hint: "Fast",
        description: "Low-latency coding and tool use.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 5,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 256_000,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.15,
            output: 0.6,
            cache_read: None,
        }),
    },
    ModelInfo {
        id: "mistral-large-latest",
        provider: "mistral",
        label: "Mistral Large (latest)",
        hint: "Legacy",
        description: "Mistral Large alias for existing selections.",
        capabilities: ModelCapabilities {
            intelligence: 5,
            speed: 3,
            cost: 3,
        },
        tags: &["vision", "tools", "coding"],
        context_limit: 256_000,
        supports_temperature: true,
        pricing: None,
    },
    ModelInfo {
        id: "mistral-medium-latest",
        provider: "mistral",
        label: "Mistral Medium 3.5",
        hint: "Legacy",
        description: "Good balance of speed and intelligence.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 4,
            cost: 4,
        },
        tags: &["vision", "tools"],
        context_limit: 256_000,
        supports_temperature: true,
        pricing: None,
    },
    ModelInfo {
        id: "codestral-latest",
        provider: "mistral",
        label: "Codestral",
        hint: "Legacy",
        description: "Purpose-built coding model from Mistral.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 4,
            cost: 4,
        },
        tags: &["coding"],
        context_limit: 128_000,
        supports_temperature: true,
        pricing: None,
    },
    ModelInfo {
        id: "qwen-3.8-27b",
        provider: "cerebras",
        label: "Qwen 3.8 27B",
        hint: "Fast",
        description: "Fast reasoning and tool use on Cerebras.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 4,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 65_536,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.99,
            output: 1.49,
            cache_read: None,
        }),
    },
    ModelInfo {
        id: "inkling-2-small",
        provider: "cerebras",
        label: "Inkling 2 Small",
        hint: "Preview",
        description: "Multimodal coding on Cerebras. Limited preview.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 4,
        },
        tags: &["vision", "reasoning", "tools", "coding"],
        context_limit: 262_144,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.19,
            output: 1.5,
            cache_read: None,
        }),
    },
    ModelInfo {
        id: "gpt-oss-120b",
        provider: "cerebras",
        label: "GPT-OSS 120B",
        hint: "Ultra-fast",
        description: "Low-latency reasoning on Cerebras.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 4,
        },
        tags: &["tools", "coding"],
        context_limit: 131_072,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.35,
            output: 0.75,
            cache_read: None,
        }),
    },
    ModelInfo {
        id: "llama3.3-70b",
        provider: "cerebras",
        label: "Llama 3.3 70B",
        hint: "Legacy",
        description: "Meta's open model on wafer-scale silicon.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 5,
            cost: 5,
        },
        tags: &["tools"],
        context_limit: 128_000,
        supports_temperature: true,
        pricing: None,
    },
    ModelInfo {
        id: "qwen-3-32b",
        provider: "cerebras",
        label: "Qwen 3 32B",
        hint: "Legacy",
        description: "Multilingual model at extreme speed.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 5,
            cost: 5,
        },
        tags: &["tools", "coding"],
        context_limit: 32_000,
        supports_temperature: true,
        pricing: None,
    },
    ModelInfo {
        id: "openai/gpt-oss-120b",
        provider: "groq",
        label: "GPT-OSS 120B",
        hint: "Balanced",
        description: "Deep reasoning and tool use with fast Groq inference.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 4,
            cost: 3,
        },
        tags: &["tools", "coding", "reasoning"],
        context_limit: 131_072,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.33,
            output: 0.71,
            cache_read: Some(0.17),
        }),
    },
    ModelInfo {
        id: "openai/gpt-oss-20b",
        provider: "groq",
        label: "GPT-OSS 20B",
        hint: "Ultra-fast",
        description: "Sub-second responses on Groq LPU.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 5,
            cost: 5,
        },
        tags: &["tools", "coding"],
        context_limit: 131_072,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.17,
            output: 0.36,
            cache_read: Some(0.09),
        }),
    },
    ModelInfo {
        id: "qwen/qwen3.8-27b",
        provider: "groq",
        label: "Qwen 3.8 27B",
        hint: "Preview",
        description: "Multimodal reasoning and tool use on Groq.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 5,
            cost: 2,
        },
        tags: &["tools", "coding", "vision", "reasoning"],
        context_limit: 131_072,
        supports_temperature: true,
        pricing: Some(ModelPricing {
            input: 0.8,
            output: 4.0,
            cache_read: None,
        }),
    },
    ModelInfo {
        id: "llama-3.3-70b-versatile",
        provider: "groq",
        label: "Llama 3.3 70B",
        hint: "Enterprise",
        description: "Available to Groq enterprise accounts.",
        capabilities: ModelCapabilities {
            intelligence: 4,
            speed: 5,
            cost: 5,
        },
        tags: &["tools"],
        context_limit: 131_072,
        supports_temperature: true,
        pricing: None,
    },
    ModelInfo {
        id: "openrouter-custom",
        provider: "openrouter",
        label: "OpenRouter",
        hint: "Configurable",
        description: "Any model on OpenRouter by id.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 3,
            cost: 3,
        },
        tags: &[],
        context_limit: 256_000,
        supports_temperature: true,
        pricing: None,
    },
    ModelInfo {
        id: "openai-compatible-custom",
        provider: "openai-compatible",
        label: "Custom endpoint",
        hint: "Configurable",
        description: "Any OpenAI-compatible endpoint.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 3,
            cost: 3,
        },
        tags: &[],
        context_limit: 128_000,
        supports_temperature: true,
        pricing: None,
    },
    ModelInfo {
        id: "lmstudio-local",
        provider: "lmstudio",
        label: "LM Studio",
        hint: "Local",
        description: "Local GGUF models via LM Studio.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 3,
            cost: 5,
        },
        tags: &[],
        context_limit: 32_000,
        supports_temperature: true,
        pricing: None,
    },
    ModelInfo {
        id: "mlx-local",
        provider: "mlx",
        label: "MLX",
        hint: "Local",
        description: "Apple-silicon models via mlx_lm.server.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 3,
            cost: 5,
        },
        tags: &[],
        context_limit: 32_000,
        supports_temperature: true,
        pricing: None,
    },
    ModelInfo {
        id: "ollama-local",
        provider: "ollama",
        label: "Ollama",
        hint: "Local",
        description: "Local models via Ollama.",
        capabilities: ModelCapabilities {
            intelligence: 3,
            speed: 3,
            cost: 5,
        },
        tags: &[],
        context_limit: 32_000,
        supports_temperature: true,
        pricing: None,
    },
];

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelSettings {
    #[serde(rename = "lmstudioBaseURL", alias = "lmstudioBaseUrl")]
    pub lmstudio_base_url: Option<String>,
    pub lmstudio_model_id: Option<String>,
    #[serde(rename = "mlxBaseURL", alias = "mlxBaseUrl")]
    pub mlx_base_url: Option<String>,
    pub mlx_model_id: Option<String>,
    #[serde(rename = "ollamaBaseURL", alias = "ollamaBaseUrl")]
    pub ollama_base_url: Option<String>,
    pub ollama_model_id: Option<String>,
    #[serde(rename = "openaiCompatibleBaseURL", alias = "openaiCompatibleBaseUrl")]
    pub openai_compatible_base_url: Option<String>,
    pub openai_compatible_model_id: Option<String>,
    pub openai_compatible_context_limit: Option<u64>,
    pub openrouter_model_id: Option<String>,
    pub custom_endpoints: Vec<CustomEndpoint>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomEndpoint {
    pub id: String,
    pub name: String,
    #[serde(rename = "baseURL", alias = "baseUrl")]
    pub base_url: String,
    pub model_id: String,
    pub context_limit: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bedrock: Option<BedrockProfile>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BedrockProfile {
    pub profile: String,
    pub region: String,
}

impl BedrockProfile {
    pub fn base_url(&self) -> Result<String, WireError> {
        if self.profile.trim().is_empty() {
            return Err(WireError("Enter an AWS profile name for Bedrock".into()));
        }
        let mut parts = self.region.split('-');
        if !matches!(
            parts.next(),
            Some("us" | "ca" | "eu" | "ap" | "sa" | "af" | "me" | "il" | "mx")
        ) || !parts.next().is_some_and(|s| {
            (2..=10).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase())
        }) || !parts
            .next()
            .is_some_and(|s| matches!(s.as_bytes(), [b'1'..=b'9'] | [b'1'..=b'9', b'0'..=b'9']))
            || parts.next().is_some()
        {
            return Err(WireError(
                "Enter a commercial AWS Region such as us-east-1".into(),
            ));
        }
        Ok(format!(
            "https://bedrock-runtime.{}.amazonaws.com/openai/v1",
            self.region
        ))
    }
}

#[derive(Clone, Debug)]
pub struct ModelTarget {
    pub protocol: Protocol,
    pub provider: &'static str,
    pub model_id: String,
    pub keyring_account: Option<String>,
    pub key_required: bool,
    pub context_limit: u64,
    pub keeps_reasoning: bool,
    pub supports_temperature: bool,
    pub(crate) bedrock: Option<BedrockProfile>,
    pub(crate) base_url: String,
}

/// Hosts written into Terax. Every other address comes from the person.
pub fn is_built_in_host(host: &str) -> bool {
    matches!(
        host,
        "api.openai.com"
            | "api.anthropic.com"
            | "generativelanguage.googleapis.com"
            | "api.x.ai"
            | "api.cerebras.ai"
            | "api.groq.com"
            | "api.deepseek.com"
            | "api.mistral.ai"
            | "openrouter.ai"
    )
}

pub fn resolve_model(model_id: &str, settings: &ModelSettings) -> Result<ModelTarget, WireError> {
    if let Some(endpoint_id) = model_id.strip_prefix("compat-") {
        let endpoint = settings
            .custom_endpoints
            .iter()
            .find(|ep| ep.id == endpoint_id)
            .ok_or_else(|| WireError("Custom endpoint was not found".into()))?;
        let base_url = match &endpoint.bedrock {
            Some(aws) if endpoint.base_url.is_empty() => aws.base_url()?,
            Some(_) => return Err(WireError("Bedrock does not accept a custom URL".into())),
            None => endpoint.base_url.clone(),
        };
        let mut target = resolve_model(
            "openai-compatible-custom",
            &ModelSettings {
                openai_compatible_base_url: Some(base_url),
                openai_compatible_model_id: Some(endpoint.model_id.clone()),
                ..ModelSettings::default()
            },
        )?;
        target.context_limit = endpoint.context_limit;
        if let Some(aws) = &endpoint.bedrock {
            target.provider = "bedrock";
            target.keyring_account = None;
            target.bedrock = Some(aws.clone());
        } else {
            target.keyring_account = Some(format!("compat-{endpoint_id}-api-key"));
        }
        return Ok(target);
    }
    let model = MODELS
        .iter()
        .find(|model| model.id == model_id)
        .ok_or_else(|| WireError("Unknown assistant model".into()))?;
    target_for_model(model, settings, None)
}

pub fn resolve_completion_model(
    provider: &str,
    model_id: &str,
    settings: &ModelSettings,
) -> Result<ModelTarget, WireError> {
    if provider == "openai-compatible" && model_id.starts_with("compat-") {
        return resolve_model(model_id, settings);
    }
    let model = MODELS
        .iter()
        .filter(|model| model.provider == provider)
        .find(|model| model.id == model_id)
        .or_else(|| MODELS.iter().find(|model| model.provider == provider))
        .ok_or_else(|| WireError("Unknown autocomplete provider".into()))?;
    target_for_model(model, settings, Some(model_id))
}

fn target_for_model(
    model: &ModelInfo,
    settings: &ModelSettings,
    completion_model: Option<&str>,
) -> Result<ModelTarget, WireError> {
    let model_id = model.id;
    let provider = PROVIDERS
        .iter()
        .find(|provider| provider.id == model.provider)
        .ok_or_else(|| WireError("Unknown assistant provider".into()))?;
    let (protocol, base_url, model_id) = match model.provider {
        "openai" => (
            Protocol::Responses,
            "https://api.openai.com/v1",
            Some(model_id),
        ),
        "anthropic" => (
            Protocol::Anthropic,
            "https://api.anthropic.com/v1",
            Some(model_id),
        ),
        "google" => (
            Protocol::Gemini,
            "https://generativelanguage.googleapis.com/v1beta",
            Some(model_id),
        ),
        "xai" => (Protocol::Chat, "https://api.x.ai/v1", Some(model_id)),
        "cerebras" => (Protocol::Chat, "https://api.cerebras.ai/v1", Some(model_id)),
        "groq" => (
            Protocol::Chat,
            "https://api.groq.com/openai/v1",
            Some(model_id),
        ),
        "deepseek" => (Protocol::Chat, "https://api.deepseek.com", Some(model_id)),
        "mistral" => (Protocol::Chat, "https://api.mistral.ai/v1", Some(model_id)),
        "openrouter" => (
            Protocol::Chat,
            "https://openrouter.ai/api/v1",
            settings.openrouter_model_id.as_deref(),
        ),
        "openai-compatible" => (
            Protocol::Chat,
            settings
                .openai_compatible_base_url
                .as_deref()
                .unwrap_or_default(),
            settings.openai_compatible_model_id.as_deref(),
        ),
        "lmstudio" => (
            Protocol::Chat,
            settings
                .lmstudio_base_url
                .as_deref()
                .unwrap_or("http://localhost:1234/v1"),
            settings.lmstudio_model_id.as_deref(),
        ),
        "mlx" => (
            Protocol::Chat,
            settings
                .mlx_base_url
                .as_deref()
                .unwrap_or("http://127.0.0.1:8080/v1"),
            settings.mlx_model_id.as_deref(),
        ),
        "ollama" => (
            Protocol::Chat,
            settings
                .ollama_base_url
                .as_deref()
                .unwrap_or("http://localhost:11434/v1"),
            settings.ollama_model_id.as_deref(),
        ),
        _ => return Err(WireError("Unknown assistant provider".into())),
    };
    let base_url = base_url.trim().trim_end_matches('/');
    if base_url.is_empty() {
        return Err(WireError(format!(
            "{} has no base URL configured",
            provider.label
        )));
    }
    let model_id = completion_model
        .filter(|id| {
            !matches!(model.provider, "lmstudio" | "mlx" | "ollama") || !id.trim().is_empty()
        })
        .or(model_id)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| WireError(format!("{} has no model ID configured", provider.label)))?;
    Ok(ModelTarget {
        protocol,
        provider: provider.id,
        model_id: model_id.to_owned(),
        keyring_account: (!provider.keyring_account.is_empty())
            .then(|| provider.keyring_account.to_owned()),
        key_required: !provider.key_optional && !provider.keyring_account.is_empty(),
        context_limit: if model.provider == "openai-compatible" {
            settings
                .openai_compatible_context_limit
                .filter(|limit| *limit > 0)
                .unwrap_or(model.context_limit)
        } else {
            model.context_limit
        },
        keeps_reasoning: model.tags.contains(&"reasoning")
            || matches!(
                model.provider,
                "openrouter" | "openai-compatible" | "lmstudio" | "mlx" | "ollama"
            ),
        supports_temperature: model.supports_temperature,
        bedrock: None,
        base_url: base_url.to_owned(),
    })
}
