import {
  commands,
  type Tab_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { sameEditorPath } from "@/core/desktopPaths";
import type { PaneCapabilities } from "@/features/panes/paneRuntime";
import { createEffect, createSignal, onCleanup } from "solid-js";

export async function recordRecentEditorFile(
  root: string | null,
  path: string,
  env: WorkspaceEnv | undefined,
) {
  if (!root || !env) return;
  const { checkReadable } = await import("@/core/pathReadPolicy");
  if (checkReadable(root).ok && checkReadable(path).ok)
    await commands.paletteRecordRecentFile(root, path, env);
}

export async function openPinnedEditor(
  spaceId: string,
  root: string | null,
  env: WorkspaceEnv | undefined,
  path: string,
  cardId?: number,
) {
  const tab = { kind: "editor" as const, path, pin: true };
  const tabId = await commands.workspaceCommand(
    cardId === undefined
      ? { kind: "openTab", spaceId, activate: true, tab }
      : { kind: "openInCard", tabId: cardId, tab },
  );
  if (tabId !== null)
    void recordRecentEditorFile(root, path, env).catch(console.error);
  return tabId;
}

type LocationRequest = {
  source: number | undefined;
  spaceId: string;
  path: string;
  line: number;
  column?: number;
};

export function createEditorOpener(ctx: {
  spaceId(): string | undefined;
  root(): string | null;
  env(): WorkspaceEnv | undefined;
  active(): Tab_Serialize | undefined;
  editor(): PaneCapabilities["editor"] | undefined;
}) {
  const [pending, setPending] = createSignal<{
    request: LocationRequest;
    tabId?: number;
  }>();
  let disposed = false;
  onCleanup(() => {
    disposed = true;
  });
  createEffect(
    () => {
      const location = pending();
      if (!location) return;
      const tab = ctx.active();
      return {
        ...location,
        activeId: tab?.id,
        activePath: tab?.kind === "editor" ? tab.path : undefined,
        spaceId: ctx.spaceId(),
        jump: ctx.editor()?.jumpTo,
      };
    },
    (value, previous) => {
      if (!value) return;
      const { request, activeId, activePath, tabId, spaceId, jump } = value;
      const atTarget = sameEditorPath(activePath, request.path);
      const leftTarget =
        previous?.request === request &&
        sameEditorPath(previous.activePath, request.path) &&
        !atTarget;
      if (
        spaceId !== request.spaceId ||
        leftTarget ||
        (activeId !== request.source &&
          (!atTarget || (tabId !== undefined && activeId !== tabId)))
      ) {
        setPending(undefined);
      } else if (atTarget && activeId === tabId && jump) {
        setPending(undefined);
        jump(request.line, request.column);
      }
    },
  );
  return async (path: string, line?: number, column?: number) => {
    const spaceId = ctx.spaceId();
    if (!spaceId) return;
    const request =
      line === undefined
        ? undefined
        : { source: ctx.active()?.id, path, line, column, spaceId };
    setPending(request && { request });
    try {
      const tabId = await openPinnedEditor(
        spaceId,
        ctx.root(),
        ctx.env(),
        path,
      );
      if (request && !disposed)
        setPending((current) =>
          current?.request !== request
            ? current
            : tabId === null
              ? undefined
              : { request, tabId },
        );
    } catch (error) {
      if (!disposed)
        setPending((current) =>
          current?.request === request ? undefined : current,
        );
      throw error;
    }
  };
}
