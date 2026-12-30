use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use specta::Type;

macro_rules! choices {
    ($name:ident { $($variant:ident = $value:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
        pub enum $name {
            $(#[serde(rename = $value)] $variant,)+
        }
    };
}

choices!(ThemePref { System = "system", Light = "light", Dark = "dark" });
choices!(BackgroundKind { None = "none", Image = "image" });
choices!(EditorTheme {
    Auto = "auto",
    Kanagawa = "kanagawa",
    KanagawaLotus = "kanagawa-lotus",
    KanagawaDragon = "kanagawa-dragon",
    TokyoNight = "tokyo-night",
    CatppuccinMocha = "catppuccin-mocha",
    CatppuccinLatte = "catppuccin-latte",
    RosePine = "rose-pine",
    RosePineDawn = "rose-pine-dawn",
    Everforest = "everforest",
    EverforestLight = "everforest-light",
    Dracula = "dracula",
    SolarizedDark = "solarized-dark",
    SolarizedLight = "solarized-light",
    Nord = "nord",
    GruvboxDark = "gruvbox-dark",
    Atomone = "atomone",
    Aura = "aura",
    Copilot = "copilot",
    GithubDark = "github-dark",
    GithubLight = "github-light",
    XcodeDark = "xcode-dark",
    XcodeLight = "xcode-light",
});
choices!(AutocompleteTrigger { Auto = "auto", Manual = "manual" });
choices!(AutocompleteProvider {
    Openai = "openai",
    Anthropic = "anthropic",
    Google = "google",
    Xai = "xai",
    Cerebras = "cerebras",
    Groq = "groq",
    Deepseek = "deepseek",
    Mistral = "mistral",
    Openrouter = "openrouter",
    OpenaiCompatible = "openai-compatible",
    Lmstudio = "lmstudio",
    Mlx = "mlx",
    Ollama = "ollama",
});
choices!(SttProvider {
    Openai = "openai",
    Groq = "groq",
    Whispercpp = "whispercpp",
    Apple = "apple",
});
choices!(TerminalRenderer { Auto = "auto", Webgpu = "webgpu", Webgl = "webgl" });
choices!(TerminalCursorStyle { Bar = "bar", Block = "block", Underline = "underline" });
choices!(TerminalFontWeight { Normal = "normal", Medium = "500", Semibold = "600", Bold = "bold" });
// The first screen: for a new person, after an update, or only the agents again.
choices!(Welcome { New = "new", Updated = "updated", Agents = "agents", Seen = "seen" });
choices!(MacOptionAsAlt { Off = "off", Left = "left", Right = "right", Both = "both" });
choices!(EditorFormatter {
    Lsp = "lsp",
    Biome = "biome",
    Prettier = "prettier",
    Ruff = "ruff",
    Rustfmt = "rustfmt",
    Gofmt = "gofmt",
    ClangFormat = "clang-format",
    Shfmt = "shfmt",
    Zigfmt = "zigfmt",
    Custom = "custom",
});
choices!(LspActivation { Enabled = "enabled", Dismissed = "dismissed" });

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CustomEndpoint {
    pub id: String,
    pub name: String,
    #[serde(rename = "baseURL")]
    pub base_url: String,
    pub model_id: String,
    pub context_limit: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub bedrock: Option<BedrockProfile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct BedrockProfile {
    pub profile: String,
    pub region: String,
}

#[derive(Debug, Deserialize, Type)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum EndpointEdit {
    Add,
    AddBedrock,
    AwsProfile(String),
    AwsRegion(String),
    Name(String),
    #[serde(rename = "baseURL")]
    BaseUrl(String),
    ModelId(String),
    ContextLimit(f64),
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LspCustomServer {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub languages: BTreeMap<String, String>,
    pub root_markers: Vec<String>,
}

macro_rules! launch_commands {
    ($($agent:ident),+ $(,)?) => {
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
        #[serde(deny_unknown_fields)]
        pub struct AgentLaunchCommands {
            $(pub $agent: String,)+
        }

        impl Default for AgentLaunchCommands {
            fn default() -> Self {
                Self { $($agent: stringify!($agent).into(),)+ }
            }
        }

        impl AgentLaunchCommands {
            pub(super) fn validate(mut self) -> Result<Self, String> {
                $(self.$agent = normalized_command(&self.$agent)
                    .ok_or_else(|| format!("{} requires a single-line command of 1 to 256 characters", stringify!($agent)))?
                    .to_owned();)+
                Ok(self)
            }

            pub(super) fn load(value: &Value) -> Self {
                Self {
                    $($agent: value.get(stringify!($agent))
                        .and_then(Value::as_str)
                        .and_then(normalized_command)
                        .unwrap_or(stringify!($agent))
                        .to_owned(),)+
                }
            }
        }
    };
}

launch_commands!(claude, codex, gemini, pi, opencode, grok);

fn normalized_command(value: &str) -> Option<&str> {
    let command = value.trim();
    (!command.is_empty()
        && command.encode_utf16().count() <= 256
        && !command.chars().any(|c| c.is_ascii_control()))
    .then_some(command)
}
