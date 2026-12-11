import type { AgentEntity_Serialize } from "@/core/commands";
import { useTopic } from "@/core/state";
import { isTauri } from "@tauri-apps/api/core";

export function useTerminalAgents() {
  const topic = isTauri()
    ? (useTopic("agents") as { value?: Record<string, AgentEntity_Serialize> })
    : undefined;
  return () => topic?.value;
}
