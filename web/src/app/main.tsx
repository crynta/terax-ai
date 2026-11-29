import { App } from "@/app/App";
import { commands } from "@/core/commands";
import { WorkspaceSubscriptions } from "@/core/workspace";
import { render } from "@solidjs/web";
import { isTauri } from "@tauri-apps/api/core";

async function start(root: HTMLElement) {
  const native = isTauri();
  if (native) await commands.workspaceBoot();
  render(
    () => (
      <>
        {native && <WorkspaceSubscriptions />}
        <App />
      </>
    ),
    root,
  );
}

const root = document.getElementById("root");
if (root) {
  void start(root).catch((error: unknown) => {
    root.textContent = `Could not open workspace. ${String(error)}`;
  });
}
