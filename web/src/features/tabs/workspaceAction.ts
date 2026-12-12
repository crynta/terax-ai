import { commands, type WorkspaceCommand_Deserialize } from "@/core/commands";
import { toast } from "@/ui/toast";

export function workspaceAction(command: WorkspaceCommand_Deserialize) {
  return commands.workspaceCommand(command).catch((error: unknown) => {
    toast.error("Workspace action failed", { description: String(error) });
  });
}
