import { commands as chatCommands } from "@/core/chatBindings";
import { commands, type Settings_Serialize } from "@/core/commands";
import { useTopic } from "@/core/state";
import {
  compatModelIdForEndpoint,
  endpointConfigured,
  MODELS,
  type ModelInfo,
  PROVIDERS,
} from "@/features/chat/config";
import { listen } from "@tauri-apps/api/event";
import type { ModelChoice } from "./ModelPicker";

export const chatClient = {
  aiSessionList: commands.aiSessionList,
  aiSessionCreate: (onlyIfEmpty = false) =>
    chatCommands.aiSessionCreate(onlyIfEmpty),
  aiSessionLoadConversation: commands.aiSessionLoadConversation,
  aiSessionSetActive: commands.aiSessionSetActive,
  aiSessionRename: commands.aiSessionRename,
  aiSessionDeleteConversation: commands.aiSessionDeleteConversation,
  watchProfiles: (changed: () => void) =>
    listen("terax://ai-agents-changed", changed),
  aiProfilesLoad: commands.aiProfilesLoad,
  aiProfilesSave: commands.aiProfilesSave,
  aiStartTurn: commands.aiStartTurn,
  aiCancelTurn: commands.aiCancelTurn,
  aiApprovalDecision: commands.aiApprovalDecision,
  aiPendingPlan: commands.aiPendingPlan,
  aiTodosLoad: commands.aiTodosLoad,
  aiPlanDecision: commands.aiPlanDecision,
  settingsUpdate: commands.settingsUpdate,
  useTurn: (id: string) => useTopic(`ai:turn:${id}`),
  models(settings?: Settings_Serialize): ModelChoice[] {
    return [
      ...MODELS.map((model: ModelInfo) => ({
        id: model.id,
        name: model.label,
        legacy: model.legacy,
        providerId: model.provider,
        provider: PROVIDERS.find((provider) => provider.id === model.provider)
          ?.label,
        description: model.description,
        keywords: [...(model.tags ?? []), model.hint, model.provider].join(" "),
      })),
      ...(settings?.customEndpoints ?? [])
        .filter((endpoint) => !endpoint.bedrock || endpointConfigured(endpoint))
        .map((endpoint) => ({
          id: compatModelIdForEndpoint(endpoint.id),
          name: endpoint.name || endpoint.modelId,
          provider: endpoint.bedrock ? "Amazon Bedrock" : "OpenAI Compatible",
          providerId: "openai-compatible" as const,
          description: endpoint.bedrock ? endpoint.modelId : undefined,
          keywords: endpoint.modelId,
        })),
    ];
  },
};
export type ChatClient = Omit<
  typeof chatClient,
  "aiTodosLoad" | "watchProfiles"
> &
  Partial<Pick<typeof chatClient, "aiTodosLoad" | "watchProfiles">>;
