import { installWindowErrorLogging } from "@/core/windowErrors";
import { loadTerminalFeature } from "@/features/terminal";
import "@/app/styles/globals.css";
import { App } from "@/app/App";
import { commands } from "@/core/commands";
import { migratePalette } from "@/core/migratePalette";
import { ThemeProvider } from "@/features/theme";
import { Toaster } from "@/ui/sonner";
import { render } from "@solidjs/web";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

async function start(root: HTMLElement) {
  if (__TERAX_BENCH__) {
    const { installBenchEarly } = await import("@/features/bench");
    await installBenchEarly();
  }
  const native = isTauri();
  const terminalFeature = native ? loadTerminalFeature() : undefined;
  if (native) {
    void migratePalette().catch((error) =>
      console.error("Could not migrate palette and updater history", error),
    );
    await commands.ptyCloseAll().catch(console.error);
    await commands.workspaceBoot();
  }
  const terminals = terminalFeature
    ? (await terminalFeature).createTerminalFeature
    : undefined;
  render(
    () => (
      <ThemeProvider mainWindow>
        <App terminals={terminals} />
        <Toaster position="bottom-right" />
      </ThemeProvider>
    ),
    root,
  );
}

installWindowErrorLogging();
const root = document.getElementById("root");
if (root) {
  void start(root)
    .catch((error: unknown) => {
      root.textContent = `Could not open workspace. ${String(error)}`;
    })
    .finally(() => {
      if (!isTauri()) return;
      const show = () => void getCurrentWindow().show().catch(console.error);
      setTimeout(show, 50);
      setTimeout(show, 500);
    });
}
