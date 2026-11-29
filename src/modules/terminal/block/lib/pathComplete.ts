import { currentWorkspaceEnv } from "@/modules/workspace";
import { invoke } from "@tauri-apps/api/core";
import { completeShellPath } from "./completeShellPath";
import { usesWindowsShell } from "./shellSyntax";
export { pathCompletionResult } from "./completeShellPath";

export function pathCompletions(token: string, cwd: string) {
  const workspace = currentWorkspaceEnv();
  return completeShellPath(
    token,
    cwd,
    usesWindowsShell(),
    () => currentWorkspaceEnv() === workspace,
    (path, showHidden) =>
      invoke("fs_read_dir", { path, showHidden, workspace }),
  );
}
