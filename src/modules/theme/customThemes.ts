import { commands } from "../../../web/src/core/bindings";
import { watchNativeTopic } from "@/modules/settings/nativeTopics";
import type { Theme } from "./types";

export function watchCustomThemes(
  listener: (themes: Theme[]) => void,
): () => void {
  return watchNativeTopic("themes:custom", listener);
}

export async function getCustomTheme(id: string): Promise<Theme | null> {
  return commands.themesCustomGet(id);
}

export async function saveCustomTheme(
  theme: Theme,
  durable = false,
): Promise<void> {
  await commands.themesCustomSave(theme, durable);
}

export async function deleteCustomTheme(id: string): Promise<void> {
  await commands.themesCustomDelete(id);
}
