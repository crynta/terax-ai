import { commands } from "../../../web/src/core/bindings";
import { watchNativeTopic } from "@/modules/settings/nativeTopics";
import type { Theme } from "./types";

export function watchCustomThemes(
  listener: (themes: Theme[]) => void,
): () => void {
  return watchNativeTopic("themes:custom", listener);
}

export async function listCustomThemes(): Promise<Theme[]> {
  let stop: (() => void) | undefined;
  try {
    return await new Promise<Theme[]>((resolve) => {
      stop = watchCustomThemes(resolve);
    });
  } finally {
    stop?.();
  }
}

export async function saveCustomTheme(theme: Theme): Promise<void> {
  await commands.themesCustomSave(theme);
}

export async function deleteCustomTheme(id: string): Promise<void> {
  await commands.themesCustomDelete(id);
}
