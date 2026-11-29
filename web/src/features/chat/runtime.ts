import { commands as chatCommands } from "@/core/chatBindings";
import { commands, type Settings_Serialize } from "@/core/commands";
import { useTopic } from "@/core/state";
import { compatModelIdForEndpoint, MODELS } from "@shared/modules/ai/config";
import { listen } from "@tauri-apps/api/event";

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
  models(settings?: Settings_Serialize) {
    return [
      ...MODELS.map((model) => ({ id: model.id, name: model.label })),
      ...(settings?.customEndpoints ?? []).map((endpoint) => ({
        id: compatModelIdForEndpoint(endpoint.id),
        name: endpoint.name || endpoint.modelId,
      })),
    ];
  },
};
export type ChatClient = Omit<
  typeof chatClient,
  "aiTodosLoad" | "watchProfiles"
> &
  Partial<Pick<typeof chatClient, "aiTodosLoad" | "watchProfiles">>;
