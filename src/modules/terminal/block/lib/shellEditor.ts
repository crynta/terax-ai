import { pathCompletions } from "./pathComplete";
import {
  createShellEditor as createEditor,
  makeCompletionSource as completionSource,
  type ShellEditorOptions,
} from "./shellEditorCore";
import { usesWindowsShell } from "./shellSyntax";
export { shellPlaceholder, type ShellEditorHandle } from "./shellEditorCore";

const environment = { windows: usesWindowsShell, paths: pathCompletions };

export function createShellEditor(
  options: Omit<ShellEditorOptions, "environment">,
) {
  return createEditor({ ...options, environment });
}

export function makeCompletionSource(
  getCommands: () => string[],
  getCwd: () => string | null,
) {
  return completionSource(getCommands, getCwd, environment);
}
