import type { ProviderId } from "./providers";

export {
  getProvider,
  KEYRING_SERVICE,
  PROVIDERS,
  type ProviderId,
  type ProviderInfo,
  providerNeedsKey,
  providerSupportsKey,
} from "./providers";

export type CustomEndpoint = {
  id: string;
  name: string;
  baseURL: string;
  modelId: string;
  contextLimit: number;
};

const COMPAT_MODEL_PREFIX = "compat-";

export function compatModelIdForEndpoint(endpointId: string): string {
  return `${COMPAT_MODEL_PREFIX}${endpointId}`;
}

export function isCompatModelId(modelId: string): boolean {
  return modelId.startsWith(COMPAT_MODEL_PREFIX);
}

export function endpointIdFromCompatModel(modelId: string): string {
  return isCompatModelId(modelId)
    ? modelId.slice(COMPAT_MODEL_PREFIX.length)
    : "";
}

/** One-shot migration of the legacy single OpenAI-compatible config into the
 *  named-endpoint list. Returns one endpoint when the old base URL + model id
 *  were both set, else empty. `id` is supplied by the caller to stay pure. */
export function migrateLegacyCompatEndpoint(
  baseURL: string,
  modelId: string,
  contextLimit: number,
  id: string,
): CustomEndpoint[] {
  if (!baseURL.trim() || !modelId.trim()) return [];
  return [{ id, name: "Custom endpoint", baseURL, modelId, contextLimit }];
}

/** 1 (lowest) – 5 (highest). For `cost`, higher = cheaper. */
type CapabilityScore = 1 | 2 | 3 | 4 | 5;

type ModelCapabilities = {
  intelligence: CapabilityScore;
  speed: CapabilityScore;
  cost: CapabilityScore;
};

type ModelTag = "vision" | "reasoning" | "tools" | "coding";

export type ModelInfo = {
  id: string;
  provider: ProviderId;
  label: string;
  /** One short word for the dropdown trigger. */
  hint: string;
  /** One-line marketing-style description shown under the label. */
  description: string;
  capabilities: ModelCapabilities;
  tags?: readonly ModelTag[];
  supportsTemperature?: boolean;
  /** Resolve saved selections, but omit these IDs from new choices. */
  legacy?: true;
};

export const MODELS = [
  // ── OpenAI ────────────────────────────────────────────────────────────────
  {
    id: "gpt-6.3-astra",
    provider: "openai",
    label: "GPT-6.3 Astra",
    hint: "Flagship",
    description: "Complex code changes and long-running tasks.",
    capabilities: { intelligence: 5, speed: 3, cost: 1 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "gpt-6.2-sol",
    provider: "openai",
    label: "GPT-6.2 Sol",
    hint: "Balanced",
    description: "Everyday coding, debugging and tool use.",
    capabilities: { intelligence: 5, speed: 4, cost: 3 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "gpt-6.1-terra",
    provider: "openai",
    label: "GPT-6.1 Terra",
    hint: "Fast",
    description: "Fast visual reasoning and code review.",
    capabilities: { intelligence: 4, speed: 5, cost: 4 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "gpt-6-luna",
    provider: "openai",
    label: "GPT-6 Luna",
    hint: "Efficient",
    description: "Short completions and high-volume tasks.",
    capabilities: { intelligence: 3, speed: 5, cost: 5 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "gpt-6.2-astra",
    provider: "openai",
    label: "GPT-6.2 Astra",
    hint: "Reasoning",
    description: "Complex debugging and multi-step coding.",
    capabilities: { intelligence: 5, speed: 3, cost: 1 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "gpt-6-astra",
    provider: "openai",
    label: "GPT-6 Astra",
    hint: "Reasoning",
    description: "Long-context reasoning and code generation.",
    capabilities: { intelligence: 5, speed: 4, cost: 1 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "gpt-5.6",
    provider: "openai",
    label: "GPT-5.6 Sol",
    hint: "Reasoning",
    description: "Reasoning and tool use for complex tasks.",
    capabilities: { intelligence: 5, speed: 4, cost: 1 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "gpt-5.6-terra",
    provider: "openai",
    label: "GPT-5.6 Terra",
    hint: "Balanced",
    description: "Strong intelligence with lower cost and latency.",
    capabilities: { intelligence: 5, speed: 4, cost: 2 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "gpt-5.6-luna",
    provider: "openai",
    label: "GPT-5.6 Luna",
    hint: "Fast",
    description: "Fast, affordable reasoning for high-volume work.",
    capabilities: { intelligence: 4, speed: 5, cost: 3 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "gpt-5.5",
    provider: "openai",
    label: "GPT-5.5",
    hint: "Reasoning",
    description: "Reasoning and code generation.",
    capabilities: { intelligence: 5, speed: 3, cost: 1 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "gpt-5.5-pro",
    provider: "openai",
    label: "GPT-5.5 Pro",
    hint: "Max",
    description:
      "Highest-accuracy version for the hardest professional and agentic tasks.",
    capabilities: { intelligence: 5, speed: 2, cost: 1 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "gpt-5.4-mini",
    provider: "openai",
    label: "GPT-5.4 mini",
    hint: "Fast",
    description: "Snappy default at low cost.",
    capabilities: { intelligence: 4, speed: 4, cost: 4 },
    tags: ["vision", "tools"],
    supportsTemperature: false,
  },
  {
    id: "gpt-5.4-nano",
    provider: "openai",
    label: "GPT-5.4 nano",
    hint: "Fastest",
    description: "Tiny and instant — great for autocomplete.",
    capabilities: { intelligence: 3, speed: 5, cost: 5 },
    tags: ["tools"],
    supportsTemperature: false,
  },
  {
    id: "gpt-5.3-codex",
    provider: "openai",
    label: "GPT-5.3 Codex",
    hint: "Coding",
    description: "Tuned for code and tool use.",
    capabilities: { intelligence: 4, speed: 4, cost: 3 },
    tags: ["tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "gpt-4.1-mini",
    provider: "openai",
    label: "GPT-4.1 mini",
    hint: "Cheap",
    description: "Ultra-cheap workhorse for bulk tasks.",
    capabilities: { intelligence: 3, speed: 4, cost: 5 },
    tags: ["vision", "tools"],
  },

  // ── Anthropic ─────────────────────────────────────────────────────────────
  {
    id: "claude-fable-5-2",
    provider: "anthropic",
    label: "Claude Fable 5.2",
    hint: "Reasoning",
    description: "Difficult reasoning and long-running tasks.",
    capabilities: { intelligence: 5, speed: 3, cost: 1 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "claude-opus-5-5",
    provider: "anthropic",
    label: "Claude Opus 5.5",
    hint: "Coding",
    description: "Multi-file changes and long coding sessions.",
    capabilities: { intelligence: 5, speed: 3, cost: 2 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "claude-sonnet-5-5",
    provider: "anthropic",
    label: "Claude Sonnet 5.5",
    hint: "Balanced",
    description: "Fast coding, analysis and tool use.",
    capabilities: { intelligence: 5, speed: 4, cost: 3 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "claude-haiku-5-5",
    provider: "anthropic",
    label: "Claude Haiku 5.5",
    hint: "Fast",
    description: "Quick edits and short completions.",
    capabilities: { intelligence: 4, speed: 5, cost: 5 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "claude-fable-5",
    provider: "anthropic",
    label: "Claude Fable 5",
    hint: "Reasoning",
    description: "Extended reasoning for complex tasks.",
    capabilities: { intelligence: 5, speed: 2, cost: 1 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "claude-sonnet-5",
    provider: "anthropic",
    label: "Claude Sonnet 5",
    hint: "Balanced",
    description: "General-purpose coding and analysis.",
    capabilities: { intelligence: 5, speed: 4, cost: 3 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "claude-opus-4-8",
    provider: "anthropic",
    label: "Claude Opus 4.8",
    hint: "Coding",
    description: "Complex reasoning and multi-step coding.",
    capabilities: { intelligence: 5, speed: 2, cost: 1 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "claude-opus-4-7",
    provider: "anthropic",
    label: "Claude Opus 4.7",
    hint: "Previous",
    description: "Previous-gen flagship for long reasoning.",
    capabilities: { intelligence: 5, speed: 2, cost: 1 },
    tags: ["vision", "reasoning", "tools", "coding"],
    supportsTemperature: false,
  },
  {
    id: "claude-sonnet-4-6",
    provider: "anthropic",
    label: "Claude Sonnet 4.6",
    hint: "Balanced",
    description: "Sweet spot of quality and speed.",
    capabilities: { intelligence: 4, speed: 4, cost: 3 },
    tags: ["vision", "tools", "coding"],
  },
  {
    id: "claude-haiku-4-5",
    provider: "anthropic",
    label: "Claude Haiku 4.5",
    hint: "Fast",
    description: "Quick, cheap, multimodal.",
    capabilities: { intelligence: 3, speed: 5, cost: 4 },
    tags: ["vision", "tools"],
  },
  {
    id: "claude-opus-4-6",
    provider: "anthropic",
    label: "Claude Opus 4.6",
    hint: "Legacy",
    description: "Previous-gen Opus.",
    capabilities: { intelligence: 5, speed: 2, cost: 1 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },

  // ── Google ────────────────────────────────────────────────────────────────
  {
    id: "gemini-4-neon",
    provider: "google",
    label: "Gemini 4 Neon",
    hint: "Fast",
    description: "Multimodal coding and multi-step reasoning.",
    capabilities: { intelligence: 5, speed: 4, cost: 2 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "gemini-4-hydrogen",
    provider: "google",
    label: "Gemini 4 Hydrogen",
    hint: "Balanced",
    description: "Everyday coding and multimodal reasoning.",
    capabilities: { intelligence: 5, speed: 3, cost: 3 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "gemini-4-carbon",
    provider: "google",
    label: "Gemini 4 Carbon",
    hint: "Flagship",
    description: "Complex reasoning and software engineering.",
    capabilities: { intelligence: 5, speed: 3, cost: 2 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "gemini-4-argon",
    provider: "google",
    label: "Gemini 4 Argon",
    legacy: true,
    hint: "Legacy",
    description: "Efficient Gemini 4 frontier reasoning model.",
    capabilities: { intelligence: 5, speed: 4, cost: 2 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "gemini-3.8-flash",
    provider: "google",
    label: "Gemini 3.8 Flash",
    hint: "Fast",
    description: "Latest Gemini flash model with great speed and quality.",
    capabilities: { intelligence: 4, speed: 5, cost: 4 },
    tags: ["vision", "tools", "coding", "reasoning"],
  },
  {
    id: "gemini-3.6-flash",
    provider: "google",
    label: "Gemini 3.6 Flash",
    hint: "Fast",
    description: "Fast Google multimodal model with great intelligence level.",
    capabilities: { intelligence: 4, speed: 5, cost: 4 },
    tags: ["vision", "tools", "coding", "reasoning"],
  },
  {
    id: "gemini-3.5-flash-lite",
    provider: "google",
    label: "Gemini 3.5 Flash-Lite",
    hint: "Lite",
    description: "Fast, cheap, and lightweight multimodal model.",
    capabilities: { intelligence: 3, speed: 5, cost: 5 },
    tags: ["vision", "tools"],
  },
  {
    id: "gemini-3.5-flash",
    provider: "google",
    label: "Gemini 3.5 Flash",
    legacy: true,
    hint: "Legacy",
    description: "High-intelligence, extremely fast multimodal model.",
    capabilities: { intelligence: 4, speed: 5, cost: 4 },
    tags: ["vision", "tools", "coding"],
  },
  {
    id: "gemini-3.1-flash-lite",
    provider: "google",
    label: "Gemini 3.1 Flash-Lite",
    hint: "Lite",
    description: "Extremely fast, cheap, and lightweight multimodal model.",
    capabilities: { intelligence: 3, speed: 5, cost: 5 },
    tags: ["vision", "tools"],
  },
  {
    id: "gemini-3.1-pro-preview",
    provider: "google",
    label: "Gemini 3.1 Pro",
    hint: "Preview",
    description: "Strong reasoning, 1M context.",
    capabilities: { intelligence: 5, speed: 3, cost: 2 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "gemini-3-flash-preview",
    provider: "google",
    label: "Gemini 3 Flash",
    hint: "Preview",
    description: "Fast multimodal, 1M context.",
    capabilities: { intelligence: 4, speed: 5, cost: 4 },
    tags: ["vision", "tools"],
  },
  {
    id: "gemini-2.5-pro",
    provider: "google",
    label: "Gemini 2.5 Pro",
    legacy: true,
    hint: "Legacy",
    description: "Production-stable Gemini.",
    capabilities: { intelligence: 4, speed: 3, cost: 3 },
    tags: ["vision", "tools", "coding"],
  },
  {
    id: "gemini-2.5-flash",
    provider: "google",
    label: "Gemini 2.5 Flash",
    legacy: true,
    hint: "Legacy",
    description: "Bulk throughput at low cost.",
    capabilities: { intelligence: 3, speed: 5, cost: 5 },
    tags: ["vision", "tools"],
  },
  // -------Gemma-----
  {
    id: "gemma-4-31b-it",
    provider: "google",
    label: "Gemma 4 31B",
    hint: "Heavy",
    description: "State-of-The-Art Google open model with great intelligence.",
    capabilities: { intelligence: 4, speed: 2, cost: 5 },
    tags: ["vision", "tools", "coding", "reasoning"],
  },
  {
    id: "gemma-4-26b-a4b-it",
    provider: "google",
    label: "Gemma 4 26B",
    hint: "Balanced",
    description: "A lighter Gemma model with fast responses mixed with raw intelligence.",
    capabilities: { intelligence: 3, speed: 4, cost: 5 },
    tags: ["vision", "tools", "coding", "reasoning"],
  },
  

  // ── xAI ───────────────────────────────────────────────────────────────────
  {
    id: "grok-4.7",
    provider: "xai",
    label: "Grok 4.7",
    hint: "Flagship",
    description: "Coding and reasoning with images and tools.",
    capabilities: { intelligence: 5, speed: 4, cost: 3 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "grok-4.5",
    provider: "xai",
    label: "Grok 4.5",
    hint: "Coding",
    description: "Code generation and tool use.",
    capabilities: { intelligence: 5, speed: 4, cost: 2 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "grok-4.20-reasoning",
    provider: "xai",
    label: "Grok 4.20 Reasoning",
    hint: "Reasoning",
    description: "Frontier reasoning with extended thinking.",
    capabilities: { intelligence: 5, speed: 2, cost: 2 },
    tags: ["reasoning", "tools", "coding"],
  },
  {
    id: "grok-4.20-non-reasoning",
    provider: "xai",
    label: "Grok 4.20",
    hint: "Fast",
    description: "Fast tier for chat and tools.",
    capabilities: { intelligence: 4, speed: 4, cost: 3 },
    tags: ["tools"],
  },
  {
    id: "grok-4-fast-reasoning",
    provider: "xai",
    label: "Grok 4 Fast",
    legacy: true,
    hint: "Legacy",
    description: "Cheaper Grok 4 with vision and reasoning.",
    capabilities: { intelligence: 4, speed: 4, cost: 4 },
    tags: ["vision", "reasoning", "tools"],
  },
  {
    id: "grok-4.3",
    provider: "xai",
    label: "Grok 4.3",
    hint: "Balanced",
    description: "Tool use with a 1M-token context window.",
    capabilities: { intelligence: 5, speed: 4, cost: 2 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "grok-build-0.1",
    provider: "xai",
    label: "Grok Build 0.1",
    legacy: true,
    hint: "Legacy",
    description:
      "Specialized fast coding model for agentic workflows (powers Grok Build CLI).",
    capabilities: { intelligence: 4, speed: 5, cost: 4 },
    tags: ["tools", "coding"],
  },

  // ── DeepSeek ──────────────────────────────────────────────────────────────
  {
    id: "deepseek-v4-pro",
    provider: "deepseek",
    label: "DeepSeek V4 Pro",
    hint: "Best",
    description: "Strong open-weight code model.",
    capabilities: { intelligence: 5, speed: 3, cost: 4 },
    tags: ["reasoning", "tools", "coding"],
  },
  {
    id: "deepseek-flash",
    provider: "deepseek",
    label: "DeepSeek V4.1 Flash",
    hint: "Fast",
    description: "Fast coding and image analysis.",
    capabilities: { intelligence: 4, speed: 5, cost: 5 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "deepseek-reasoner",
    provider: "deepseek",
    label: "DeepSeek Reasoner",
    legacy: true,
    hint: "Legacy",
    description: "Chain-of-thought at open-weight prices.",
    capabilities: { intelligence: 5, speed: 2, cost: 4 },
    tags: ["reasoning", "coding"],
  },

  // ── Mistral ────────────────────────────────────────────────────────────────
  {
    id: "mistral-large-4-0",
    provider: "mistral",
    label: "Mistral Large 4",
    hint: "Reasoning",
    description: "Large codebases and visual reasoning.",
    capabilities: { intelligence: 5, speed: 3, cost: 4 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "mistral-small-latest",
    provider: "mistral",
    label: "Mistral Small 4",
    hint: "Fast",
    description: "Low-latency coding and tool use.",
    capabilities: { intelligence: 4, speed: 5, cost: 5 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "mistral-large-latest",
    provider: "mistral",
    label: "Mistral Large (latest)",
    legacy: true,
    hint: "Legacy",
    description: "Mistral Large alias for existing selections.",
    capabilities: { intelligence: 5, speed: 3, cost: 3 },
    tags: ["vision", "tools", "coding"],
  },
  {
    id: "mistral-medium-latest",
    provider: "mistral",
    label: "Mistral Medium 3.5",
    legacy: true,
    hint: "Legacy",
    description: "Good balance of speed and intelligence.",
    capabilities: { intelligence: 4, speed: 4, cost: 4 },
    tags: ["vision", "tools"],
  },
  {
    id: "codestral-latest",
    provider: "mistral",
    label: "Codestral",
    legacy: true,
    hint: "Legacy",
    description: "Purpose-built coding model from Mistral.",
    capabilities: { intelligence: 4, speed: 4, cost: 4 },
    tags: ["coding"],
  },

  // ── Cerebras (autocomplete-tier) ──────────────────────────────────────────
  {
    id: "qwen-3.8-27b",
    provider: "cerebras",
    label: "Qwen 3.8 27B",
    hint: "Fast",
    description: "Fast reasoning and tool use on Cerebras.",
    capabilities: { intelligence: 4, speed: 5, cost: 4 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "inkling-2-small",
    provider: "cerebras",
    label: "Inkling 2 Small",
    hint: "Preview",
    description: "Multimodal coding on Cerebras. Limited preview.",
    capabilities: { intelligence: 4, speed: 5, cost: 4 },
    tags: ["vision", "reasoning", "tools", "coding"],
  },
  {
    id: "gpt-oss-120b",
    provider: "cerebras",
    label: "GPT-OSS 120B",
    hint: "Ultra-fast",
    description: "Low-latency reasoning on Cerebras.",
    capabilities: { intelligence: 4, speed: 5, cost: 4 },
    tags: ["tools", "coding"],
  },
  {
    id: "llama3.3-70b",
    provider: "cerebras",
    label: "Llama 3.3 70B",
    legacy: true,
    hint: "Legacy",
    description: "Meta's open model on wafer-scale silicon.",
    capabilities: { intelligence: 3, speed: 5, cost: 5 },
    tags: ["tools"],
  },
  {
    id: "qwen-3-32b",
    provider: "cerebras",
    label: "Qwen 3 32B",
    legacy: true,
    hint: "Legacy",
    description: "Multilingual model at extreme speed.",
    capabilities: { intelligence: 3, speed: 5, cost: 5 },
    tags: ["tools", "coding"],
  },

  // ── Groq ──────────────────────────────────────────────

  {
    id: "openai/gpt-oss-120b",
    provider: "groq",
    label: "GPT-OSS 120B",
    hint: "Balanced",
    description: "Deep reasoning and tool use with fast Groq inference.",
    capabilities: { intelligence: 4, speed: 4, cost: 3 },
    tags: ["tools", "coding", "reasoning"],
  },
  {
    id: "openai/gpt-oss-20b",
    provider: "groq",
    label: "GPT-OSS 20B",
    hint: "Ultra-fast",
    description: "Sub-second responses on Groq LPU.",
    capabilities: { intelligence: 3, speed: 5, cost: 5 },
    tags: ["tools", "coding"],
  },
  {
    id: "qwen/qwen3.8-27b",
    provider: "groq",
    label: "Qwen 3.8 27B",
    hint: "Preview",
    description: "Multimodal reasoning and tool use on Groq.",
    capabilities: { intelligence: 3, speed: 5, cost: 2 },
    tags: ["tools", "coding", "vision", "reasoning"],
  },
  {
    id: "llama-3.3-70b-versatile",
    provider: "groq",
    label: "Llama 3.3 70B",
    hint: "Enterprise",
    description: "Available to Groq enterprise accounts.",
    capabilities: { intelligence: 4, speed: 5, cost: 5 },
    tags: ["tools"],
  },

  // ── OpenRouter (gateway; model id is user-supplied at runtime) ────────────
  {
    id: "openrouter-custom",
    provider: "openrouter",
    label: "OpenRouter",
    hint: "Configurable",
    description: "Any model on OpenRouter by id.",
    capabilities: { intelligence: 3, speed: 3, cost: 3 },
  },

  // ── Generic OpenAI-compatible (user-defined endpoint) ─────────────────────
  {
    id: "openai-compatible-custom",
    provider: "openai-compatible",
    label: "Custom endpoint",
    hint: "Configurable",
    description: "Any OpenAI-compatible endpoint.",
    capabilities: { intelligence: 3, speed: 3, cost: 3 },
  },

  // ── LM Studio (local; model id is user-supplied at runtime) ───────────────
  {
    id: "lmstudio-local",
    provider: "lmstudio",
    label: "LM Studio",
    hint: "Local",
    description: "Local GGUF models via LM Studio.",
    capabilities: { intelligence: 3, speed: 3, cost: 5 },
  },

  // ── MLX (local; Apple-silicon; model id is user-supplied at runtime) ──────
  {
    id: "mlx-local",
    provider: "mlx",
    label: "MLX",
    hint: "Local",
    description: "Apple-silicon models via mlx_lm.server.",
    capabilities: { intelligence: 3, speed: 3, cost: 5 },
  },

  // ── Ollama (local; model id is user-supplied at runtime) ──────────────────
  {
    id: "ollama-local",
    provider: "ollama",
    label: "Ollama",
    hint: "Local",
    description: "Local models via Ollama.",
    capabilities: { intelligence: 3, speed: 3, cost: 5 },
  },
] as const satisfies readonly ModelInfo[];

export type ModelId = (typeof MODELS)[number]["id"];

export function getPickerModels(): readonly ModelInfo[] {
  return MODELS.filter((model: ModelInfo) => !model.legacy);
}

export function getCompatModelInfo(
  modelId: string,
  endpoints: readonly CustomEndpoint[],
): ModelInfo {
  const eid = endpointIdFromCompatModel(modelId);
  const ep = endpoints.find((e) => e.id === eid);
  const name = ep?.name || "Custom endpoint";
  return {
    id: modelId,
    provider: "openai-compatible",
    label: ep?.modelId || name,
    hint: name,
    description: ep
      ? `${name} — ${ep.baseURL}`
      : "Custom OpenAI-compatible endpoint",
    capabilities: { intelligence: 3, speed: 3, cost: 3 },
  };
}

export function resolveModel(
  modelId: string,
  endpoints: readonly CustomEndpoint[] = [],
): ModelInfo {
  if (isCompatModelId(modelId)) return getCompatModelInfo(modelId, endpoints);
  const m = MODELS.find((x) => x.id === modelId);
  if (!m) throw new Error(`Unknown model: ${modelId}`);
  return m;
}

const FREEFORM_PROVIDERS: ReadonlySet<ProviderId> = new Set([
  "openrouter",
  "openai-compatible",
  "lmstudio",
  "mlx",
  "ollama",
]);

// Reasoning models reject tool-call turns whose reasoning was stripped; keep it.
export function modelKeepsReasoning(m: ModelInfo): boolean {
  return (
    (m.tags?.includes("reasoning") ?? false) ||
    FREEFORM_PROVIDERS.has(m.provider)
  );
}

export function modelSupportsTemperature(
  provider: ProviderId,
  modelId: string,
): boolean {
  const model: ModelInfo | undefined = MODELS.find(
    (m) => m.provider === provider && m.id === modelId,
  );
  return model?.supportsTemperature !== false;
}

export function modelUsesReasoningTokens(
  provider: ProviderId,
  modelId: string,
): boolean {
  const model: ModelInfo | undefined = MODELS.find(
    (m) => m.provider === provider && m.id === modelId,
  );
  return (
    (model?.tags?.includes("reasoning") ?? false) ||
    (provider === "openai" && /^gpt-5(?:[.-]|$)/.test(modelId)) ||
    /\bgpt-oss\b/i.test(modelId)
  );
}

export const DEFAULT_MODEL_ID: ModelId = "gpt-5.4-mini";

/** Approximate context window (in tokens) per model. Used for the
 *  context-usage indicator in the AI mini-window header. Conservative
 *  estimates — actual provider limits may shift. */
export const MODEL_CONTEXT_LIMITS: Record<string, number> = {
  "gpt-6.3-astra": 1_050_000,
  "gpt-6.2-sol": 1_050_000,
  "gpt-6.1-terra": 1_050_000,
  "gpt-6-luna": 1_050_000,
  "gpt-6.2-astra": 1_050_000,
  "gpt-6-astra": 1_050_000,
  "gpt-5.6": 1_050_000,
  "gpt-5.6-terra": 1_050_000,
  "gpt-5.6-luna": 1_050_000,
  "gpt-5.5": 1_050_000,
  "gpt-5.5-pro": 1_050_000,
  "gpt-5.4-mini": 400_000,
  "gpt-5.4-nano": 400_000,
  "gpt-5.3-codex": 400_000,
  "gpt-4.1-mini": 1_047_576,
  "claude-fable-5-2": 1_000_000,
  "claude-opus-5-5": 1_000_000,
  "claude-sonnet-5-5": 1_000_000,
  "claude-haiku-5-5": 1_000_000,
  "claude-fable-5": 1_000_000,
  "claude-sonnet-5": 1_000_000,
  "claude-opus-4-7": 1_000_000,
  "claude-opus-4-8": 1_000_000,
  "claude-sonnet-4-6": 1_000_000,
  "claude-haiku-4-5": 200_000,
  "claude-opus-4-6": 1_000_000,
  "gemini-3.8-flash": 1_048_576,
  "gemini-3.6-flash": 1_048_576,
  "gemini-3.5-flash": 1_048_576,
  "gemini-3.5-flash-lite": 1_048_576,
  "gemini-3.1-flash-lite": 1_048_576,
  "gemini-3.1-pro-preview": 1_048_576,
  "gemini-4-neon": 1_048_576,
  "gemini-4-hydrogen": 1_048_576,
  "gemini-4-carbon": 1_048_576,
  "gemini-4-argon": 1_048_576,
  "gemini-3-flash-preview": 1_048_576,
  "gemini-2.5-pro": 1_048_576,
  "gemini-2.5-flash": 1_048_576,
  "gemma-4-26b-a4b-it": 262_144,
  "gemma-4-31b-it": 262_144,
  "grok-4.7": 500_000,
  "grok-4.5": 500_000,
  "grok-4.20-reasoning": 1_000_000,
  "grok-4.20-non-reasoning": 1_000_000,
  "grok-4-fast-reasoning": 1_000_000,
  "grok-4.3": 1_000_000,
  "grok-build-0.1": 256_000,
  "deepseek-v4-pro": 1_000_000,
  "deepseek-flash": 1_000_000,
  "deepseek-reasoner": 128_000,
  "qwen-3.8-27b": 65_536,
  "inkling-2-small": 262_144,
  "gpt-oss-120b": 131_072,
  "llama3.3-70b": 128_000,
  "qwen-3-32b": 32_000,
  "openai/gpt-oss-120b": 131_072,
  "openai/gpt-oss-20b": 131_072,
  "llama-3.3-70b-versatile": 131_072,
  "qwen/qwen3.8-27b": 131_072,
  "openrouter-custom": 256_000,
  "openai-compatible-custom": 128_000,
  "lmstudio-local": 32_000,
  "mlx-local": 32_000,
  "ollama-local": 32_000,
  "mistral-large-4-0": 1_000_000,
  "mistral-small-latest": 256_000,
  "mistral-large-latest": 256_000,
  "mistral-medium-latest": 256_000,
  "codestral-latest": 128_000,
};

export function getModelContextLimit(
  modelId: string | undefined,
  compatOverride?: number,
): number {
  if (!modelId) return 128_000;
  if (isCompatModelId(modelId)) return compatOverride ?? 128_000;
  if (modelId === "openai-compatible-custom" && compatOverride)
    return compatOverride;
  return MODEL_CONTEXT_LIMITS[modelId] ?? 128_000;
}

type ContextLimitEndpoint = { id: string; contextLimit?: number | null };

/** The context window configured on the endpoint behind a compat model id.
 *  Named endpoints carry their own limit; the legacy global override only
 *  applies to the generic OpenAI-compatible model. */
export function endpointContextLimit(
  modelId: string | undefined,
  endpoints: readonly ContextLimitEndpoint[] | undefined,
): number | undefined {
  if (!modelId || !isCompatModelId(modelId) || !endpoints) return undefined;
  const id = endpointIdFromCompatModel(modelId);
  const endpoint = endpoints.find((item) => item.id === id);
  return endpoint?.contextLimit ?? undefined;
}

export type ModelPricing = {
  input: number;
  output: number;
  cacheRead?: number;
};

// Standard text rates per million tokens, using short-context and off-peak rates.
export const MODEL_PRICING: Record<string, ModelPricing> = {
  "gpt-6.3-astra": { input: 8, output: 40, cacheRead: 0.4 },
  "gpt-6.2-sol": { input: 2, output: 10, cacheRead: 0.1 },
  "gpt-6.1-terra": { input: 1, output: 5, cacheRead: 0.05 },
  "gpt-6-luna": { input: 0.1, output: 0.5, cacheRead: 0.01 },
  "gpt-6.2-astra": { input: 8, output: 40, cacheRead: 0.4 },
  "gpt-6-astra": { input: 10, output: 50, cacheRead: 1 },
  "gpt-5.6": { input: 5, output: 30, cacheRead: 0.5 },
  "gpt-5.6-terra": { input: 2, output: 12, cacheRead: 0.2 },
  "gpt-5.6-luna": { input: 0.2, output: 1.2, cacheRead: 0.02 },
  "gpt-5.5": { input: 5, output: 30, cacheRead: 0.5 },
  "gpt-5.5-pro": { input: 30, output: 180 },
  "gpt-5.4-mini": { input: 0.75, output: 4.5, cacheRead: 0.075 },
  "gpt-5.4-nano": { input: 0.2, output: 1.25, cacheRead: 0.02 },
  "gpt-5.3-codex": { input: 1.75, output: 14, cacheRead: 0.175 },
  "gpt-4.1-mini": { input: 0.4, output: 1.6, cacheRead: 0.1 },
  "claude-fable-5-2": { input: 8, output: 40, cacheRead: 0.2 },
  "claude-opus-5-5": { input: 4, output: 20, cacheRead: 0.2 },
  "claude-sonnet-5-5": { input: 2, output: 10, cacheRead: 0.1 },
  "claude-haiku-5-5": { input: 0.1, output: 0.5, cacheRead: 0.01 },
  "claude-fable-5": { input: 10, output: 50, cacheRead: 1 },
  "claude-sonnet-5": { input: 2, output: 10, cacheRead: 0.2 },
  "claude-opus-4-7": { input: 5, output: 25, cacheRead: 0.5 },
  "claude-opus-4-8": { input: 5, output: 25, cacheRead: 0.5 },
  "claude-opus-4-6": { input: 5, output: 25, cacheRead: 0.5 },
  "claude-sonnet-4-6": { input: 3, output: 15, cacheRead: 0.3 },
  "claude-haiku-4-5": { input: 1, output: 5, cacheRead: 0.1 },
  "gemini-3.8-flash": { input: 0.75, output: 3.75, cacheRead: 0.075 },
  "gemini-3.6-flash": { input: 0.75, output: 3.75, cacheRead: 0.075 },
  "gemini-3.5-flash": { input: 0.75, output: 3.75, cacheRead: 0.075 },
  "gemini-3.5-flash-lite": { input: 0.3, output: 2.5, cacheRead: 0.03 },
  "gemini-3.1-flash-lite": { input: 0.25, output: 1.5, cacheRead: 0.025 },
  "gemini-3.1-pro-preview": { input: 2, output: 12, cacheRead: 0.2 },
  "gemini-4-neon": { input: 3, output: 15, cacheRead: 0.15 },
  "gemini-4-hydrogen": { input: 1.5, output: 7.5, cacheRead: 0.075 },
  "gemini-4-carbon": { input: 4, output: 20, cacheRead: 0.20 },
  "gemini-4-argon": { input: 4, output: 20, cacheRead: 0.20 },
  "gemini-3-flash-preview": { input: 0.5, output: 3, cacheRead: 0.05 },
  "gemini-2.5-pro": { input: 0.75, output: 3.75, cacheRead: 0.075 },
  "gemini-2.5-flash": { input: 0.3, output: 2.5, cacheRead: 0.03 },
  "gemma-4-26b-a4b-it":{ input: 0, output: 0, cacheRead: 0 },
  "gemma-4-31b-it":{ input: 0, output: 0, cacheRead: 0 },
  "grok-4.7": { input: 2, output: 6, cacheRead: 0.5 },
  "grok-4.5": { input: 2, output: 6, cacheRead: 0.3 },
  "grok-4.20-reasoning": { input: 1.25, output: 2.5, cacheRead: 0.2 },
  "grok-4.20-non-reasoning": { input: 1.25, output: 2.5, cacheRead: 0.2 },
  "grok-4-fast-reasoning": { input: 1.25, output: 2.5, cacheRead: 0.2 },
  "grok-4.3": { input: 1.25, output: 2.5, cacheRead: 0.2 },
  "grok-build-0.1": { input: 1, output: 2 },
  "deepseek-v4-pro": { input: 0.66, output: 1.98, cacheRead: 0.022 },
  "deepseek-flash": { input: 0.15, output: 0.6, cacheRead: 0.003 },
  "deepseek-reasoner": { input: 0.55, output: 2.19, cacheRead: 0.14 },
  "mistral-large-4-0": { input: 0.7, output: 2.1, cacheRead: 0.07 },
  "mistral-small-latest": { input: 0.15, output: 0.6 },
  "qwen-3.8-27b": { input: 0.99, output: 1.49 },
  "inkling-2-small": { input: 0.19, output: 1.5 },
  "gpt-oss-120b": { input: 0.35, output: 0.75 },
  "openai/gpt-oss-120b": { input: 0.33, output: 0.71, cacheRead: 0.17 },
  "openai/gpt-oss-20b": { input: 0.17, output: 0.36, cacheRead: 0.09 },
  "qwen/qwen3.8-27b": { input: 0.8, output: 4 },
};

export function estimateCost(
  modelId: string | undefined,
  usage: {
    inputTokens: number;
    outputTokens: number;
    cachedInputTokens: number;
  },
): number | null {
  if (!modelId) return null;
  const p = MODEL_PRICING[modelId];
  if (!p) return null;
  const fresh = Math.max(0, usage.inputTokens - usage.cachedInputTokens);
  const cached = usage.cachedInputTokens;
  return (
    (fresh * p.input +
      cached * (p.cacheRead ?? p.input) +
      usage.outputTokens * p.output) /
    1_000_000
  );
}

/** Curated list of fast models suitable for inline completion (speed ≥ 4). */
export function getAutocompleteEligibleModels(): readonly ModelInfo[] {
  return getPickerModels().filter(
    (m) => m.capabilities.speed >= 4 && m.id !== "openai-compatible-custom",
  );
}

export type SttProvider = "openai" | "groq" | "whispercpp";

export const STT_PROVIDER_LABELS: Record<SttProvider, string> = {
  openai: "OpenAI Whisper",
  groq: "Groq Whisper",
  whispercpp: "Whisper.cpp (local)",
};
export const WHISPERCPP_DEFAULT_BASE_URL = "http://127.0.0.1:8080";
