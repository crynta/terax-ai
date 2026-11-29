import "@shared/styles/globals.css";
import { App } from "@/app/App";
import { migratePalette } from "@/core/migratePalette";
import { ThemeProvider } from "@/features/theme/ThemeProvider";
import { Toaster } from "@/ui/sonner";
import { commands } from "@/core/commands";
import { WorkspaceSubscriptions } from "@/core/workspace";
import { render } from "@solidjs/web";
import { isTauri } from "@tauri-apps/api/core";

async function start(root: HTMLElement) {
  const native = isTauri();
  if (native) {
    void migratePalette().catch(error => console.error("Could not migrate palette history", error));
    await commands.workspaceBoot();
  }
  render(
    () => (
      <ThemeProvider mainWindow>
        {native && <WorkspaceSubscriptions />}
        <App />
        <Toaster position="bottom-right" />
      </ThemeProvider>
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
