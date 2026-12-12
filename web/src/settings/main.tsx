import { installWindowErrorLogging } from "@/core/windowErrors";
import "@/app/styles/globals.css";
import { ThemeProvider } from "@/features/theme";
import { SettingsWindow } from "@/features/settings";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Toaster } from "@/ui/sonner";
import { render } from "@solidjs/web";

installWindowErrorLogging();
const root = document.getElementById("settings-root");
if (root) {
  render(
    () => (
      <ThemeProvider>
        <SettingsWindow />
        <Toaster position="bottom-right" />
      </ThemeProvider>
    ),
    root,
  );
  if (isTauri()) {
    const show = () => void getCurrentWindow().show().catch(console.error);
    setTimeout(show, 50);
    setTimeout(show, 500);
  }
}
