import type {
  SpaceView_Serialize,
  WorkspaceView_Serialize,
} from "@/core/commands";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { onSettled } from "solid-js";

export const THEME_EDIT_EVENT = "terax://theme-edit";
export type ThemeEditRequest =
  | { action: "create" }
  | { action: "edit"; id: string };

const themeIdPattern = /^[a-z0-9][a-z0-9-]{1,63}$/;
const themeFileNamePattern = /^([a-z0-9][a-z0-9-]{1,63})\.terax-theme$/;

function themeEditRequest(value: unknown): ThemeEditRequest | undefined {
  if (value === null || typeof value !== "object" || !("action" in value))
    return;
  if (value.action === "create") return { action: "create" };
  if (
    value.action === "edit" &&
    "id" in value &&
    typeof value.id === "string" &&
    themeIdPattern.test(value.id)
  )
    return { action: "edit", id: value.id };
}

function themeFileId(path: string) {
  return themeFileNamePattern.exec(path.split(/[\\/]/).at(-1) ?? "")?.[1];
}

export function installThemeEditing(options: {
  native: boolean;
  workspace: () => WorkspaceView_Serialize | undefined;
  space: () => SpaceView_Serialize | undefined;
  reportError: (error: unknown) => void;
}) {
  if (!options.native) return;
  onSettled(() => {
    let alive = true;
    let pending = Promise.resolve();
    const listeners: UnlistenFn[] = [];
    const editing = new Set<string>();
    const track = (registration: Promise<UnlistenFn>) => {
      void registration
        .then((stop) => {
          if (alive) listeners.push(stop);
          else stop();
        })
        .catch((error) => {
          if (alive) options.reportError(error);
        });
    };
    const enqueue = (action: () => Promise<void>) => {
      pending = pending
        .then(async () => {
          if (alive) await action();
        })
        .catch((error) => {
          if (alive) options.reportError(error);
        });
    };
    track(
      listen<unknown>(THEME_EDIT_EVENT, ({ payload }) => {
        const request = themeEditRequest(payload);
        if (!request) return;
        const key =
          request.action === "create" ? "create" : `edit:${request.id}`;
        if (editing.has(key)) return;
        editing.add(key);
        enqueue(async () => {
          try {
            const { openThemeEditor } = await import("./themeEditor");
            if (alive)
              await openThemeEditor(request, options.workspace, options.space);
          } finally {
            editing.delete(key);
          }
        });
      }),
    );
    track(
      listen<unknown>("fs:file-written", ({ payload }) => {
        if (
          payload === null ||
          typeof payload !== "object" ||
          !("source" in payload) ||
          payload.source !== "editor" ||
          !("path" in payload) ||
          typeof payload.path !== "string"
        )
          return;
        const path = payload.path;
        const id = themeFileId(path);
        if (!id) return;
        enqueue(async () => {
          const { ingestThemeFile } = await import("./themeEditor");
          if (alive) await ingestThemeFile(path, id);
        });
      }),
    );
    return () => {
      alive = false;
      for (const stop of listeners) stop();
    };
  });
}
