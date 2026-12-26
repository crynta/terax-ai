import { commands, type Welcome } from "@/core/commands";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";

/** The main window shows its first screen again, whole or for the agents. */
export async function showWelcome(kind: Welcome) {
  await commands.settingsUpdate({ welcome: kind }, null);
  await (await WebviewWindow.getByLabel("main"))?.setFocus();
}
