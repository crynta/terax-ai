import type { Settings_Serialize, WorkspaceEnv } from "@/core/commands";
import { serverForLanguage } from "@/core/lspPresets";
import { toast } from "@/ui/toast";
import type { EditorView } from "@codemirror/view";
import { createEffect, createMemo, createSignal } from "solid-js";
import { emptyLspPreferences, LspProvider, useLspRuntime } from "./LspProvider";
import type { LspDocHandle } from "./sessionController";

export { LspProvider, useLspRuntime };

export function createEditorLsp(
  input: () => {
    tabId: number;
    path: string;
    langId: string | null;
    ready: boolean;
    environment?: WorkspaceEnv;
    settings?: Settings_Serialize;
    navigate?: (path: string, line: number, column: number) => void;
  },
) {
  const runtime = useLspRuntime();
  const [active, setActive] = createSignal<LspDocHandle>();
  const eligible = createMemo(
    () => {
      const { tabId, path, langId, ready, environment, settings } = input();
      if (!ready || !langId || !runtime || environment?.kind !== "local")
        return null;
      const prefs = settings ?? emptyLspPreferences;
      const preset = serverForLanguage(
        langId,
        prefs.lspCustomServers,
        prefs.lspActivation,
      );
      if (!preset || prefs.lspActivation[preset.id] !== "enabled") return null;
      return {
        tabId,
        path,
        langId,
        presetId: preset.id,
        generation: runtime.status.generations[preset.id] ?? 0,
      };
    },
    {
      equals: (previous, next) =>
        previous === next ||
        (previous !== null &&
          next !== null &&
          previous.tabId === next.tabId &&
          previous.path === next.path &&
          previous.langId === next.langId &&
          previous.presetId === next.presetId &&
          previous.generation === next.generation),
    },
  );

  createEffect(eligible, (document) => {
    if (!runtime || !document) return;
    let cancelled = false;
    let release: (() => void) | undefined;
    void runtime
      .load()
      .then(async (service) => {
        if (cancelled) return;
        const handle = await service.acquireDocExtension(
          document,
          (path, line, column) => {
            if (!cancelled) input().navigate?.(path, line, column);
          },
        );
        if (!handle) return;
        if (cancelled) handle.release();
        else {
          release = handle.release;
          setActive(handle);
        }
      })
      .catch((error) =>
        toast.error("Could not start language support", {
          description: String(error),
        }),
      );
    return () => {
      cancelled = true;
      setActive(undefined);
      release?.();
    };
  });

  return {
    extension: () => active()?.extension ?? null,
    saved: () => active()?.saved(),
    format: async (view: EditorView) =>
      runtime && active()
        ? (await runtime.load()).lspFormatDocument(view)
        : ("unsupported" as const),
  };
}
