import {
  commands,
  type Tab_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { drivePathKey } from "@/core/desktopPaths";
import type { PaneCapabilities } from "@/features/panes/paneRuntime";
import { createEffect, createSignal, onCleanup } from "solid-js";

export async function openPinnedEditor(
  spaceId: string,
  root: string | null,
  env: WorkspaceEnv | undefined,
  path: string,
) {
  const tabId = await commands.workspaceCommand({
    kind: "openTab",
    spaceId,
    activate: true,
    tab: { kind: "editor", path, pin: true },
  });
  if (tabId !== null && root && env)
    void commands.paletteRecordRecentFile(root, path, env).catch(console.error);
  return tabId;
}

type LocationRequest = {
  source: number | undefined;
  spaceId: string;
  path: string;
  line: number;
  column?: number;
};

// Rust matches editor tabs by exact path. Prefer an exact match if an older
// workspace already has both spellings, otherwise reuse the existing spelling.
function editorPath(target: string, tabs: readonly Tab_Serialize[]): string {
  const key = drivePathKey(target);
  if (!key) return target;
  let match: string | undefined;
  for (const tab of tabs) {
    if (tab.kind !== "editor") continue;
    if (tab.path === target) return target;
    if (!match && drivePathKey(tab.path) === key) match = tab.path;
  }
  return match ?? target;
}

export function createEditorOpener(ctx: {
  spaceId(): string | undefined;
  tabs(): readonly Tab_Serialize[];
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
      const atTarget = activePath === request.path;
      const leftTarget =
        previous?.request === request &&
        previous.activePath === request.path &&
        !atTarget;
      if (
        spaceId !== request.spaceId ||
        leftTarget ||
        (!atTarget && activeId !== request.source)
      ) {
        setPending(undefined);
      } else if (atTarget && activeId === tabId && jump) {
        setPending(undefined);
        jump(request.line, request.column);
      }
    },
  );
  return async (target: string, line?: number, column?: number) => {
    const spaceId = ctx.spaceId();
    if (!spaceId) return;
    const env = ctx.env();
    const path =
      env?.kind === "local" ? editorPath(target, ctx.tabs()) : target;
    const request =
      line === undefined
        ? undefined
        : { source: ctx.active()?.id, path, line, column, spaceId };
    setPending(request && { request });
    try {
      const tabId = await openPinnedEditor(spaceId, ctx.root(), env, path);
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
