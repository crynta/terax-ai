export {
  compatModelIdForEndpoint,
  DEFAULT_MODEL_ID,
  endpointConfigured,
  getAutocompleteEligibleModels,
  getCompatModelInfo,
  getPickerModels,
  getProvider,
  isCompatModelId,
  KEYRING_SERVICE,
  MODELS,
  type ModelInfo,
  PROVIDERS,
  type ProviderId,
  type ProviderInfo,
  providerNeedsKey,
  providerSupportsKey,
  STT_PROVIDER_LABELS,
  WHISPERCPP_DEFAULT_BASE_URL,
} from "./config";
export { BUILTIN_AGENTS, newAgentId } from "./lib/agents";
export { isValidHandle, newSnippetId, normalizeHandle } from "./lib/snippets";

export const loadChatSurface = () => import("./ChatSurface");
export const loadChatMarkdown = () => import("./ChatMarkdown");
export const loadChatIntegrations = () => import("./nativeIntegrations");
