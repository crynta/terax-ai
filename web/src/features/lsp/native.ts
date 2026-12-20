import type { WorkspaceEnv } from "@/core/commands";
import { type Channel, invoke } from "@tauri-apps/api/core";
import type { LspExitInfo, LspSpawnConfig } from "./sessionController";

// The generated command registry leaves binary response channels on the raw handler.
export function spawnLanguageServer(
  config: LspSpawnConfig,
  workspace: WorkspaceEnv,
  onMessage: Channel<ArrayBuffer>,
  onExit: Channel<LspExitInfo>,
): Promise<number> {
  return invoke<number>("lsp_spawn", {
    command: config.command,
    args: config.args,
    env: config.env ?? null,
    root: config.root,
    presetId: config.presetId,
    sessionSlot: config.sessionSlot,
    maxRssMb: config.maxMemoryMb ?? null,
    workspace,
    onMessage,
    onExit,
  });
}
