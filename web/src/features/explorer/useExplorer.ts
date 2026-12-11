import {
  commands,
  type Meta,
  type Preferences,
  type WorkspaceEnv,
} from "@/core/commands";
import { useStateStreamToken, useTopic } from "@/core/state";
import {
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  untrack,
} from "solid-js";
import type { TreeNodes } from "./tree";

type Options = {
  rootPath: string;
  spaceId: string;
  workspace?: WorkspaceEnv | null;
  visible?: boolean;
  preferences: Preferences;
};

const empty: TreeNodes = {};

export function useExplorer(
  props: Options,
  reportError: (error: unknown) => void,
) {
  const token = useStateStreamToken();
  const isVisible = () => props.visible !== false;
  const [id, setId] = createSignal<string>();
  const [openingError, setOpeningError] = createSignal("");
  const [retryCount, retry] = createSignal(0);
  let current: string | undefined;
  let appliedPreferences: Preferences | undefined;
  // Reopening and updating preferences both write the native root.
  let pending = Promise.resolve();

  createEffect(
    () => [isVisible(), token(), retryCount()] as const,
    ([visible, session]) => {
      current = undefined;
      setId(undefined);
      setOpeningError("");
      if (!visible || !session) return;
      let live = true;
      pending = pending
        .then(async () => {
          if (!live || !isVisible()) return;
          const preferences = untrack(() => ({ ...props.preferences }));
          const rootId = await commands.explorerOpen(
            props.spaceId,
            props.rootPath,
            props.workspace ?? null,
            preferences,
            session,
          );
          if (!live || !isVisible()) return;
          appliedPreferences = preferences;
          current = rootId;
          setId(rootId);
        })
        .catch((error) => {
          if (live) setOpeningError(String(error));
        });
      return () => {
        live = false;
        current = undefined;
      };
    },
  );
  const stores = createMemo(() => {
    const rootId = id();
    if (!rootId) return;
    return {
      tree: useTopic(`explorer:${rootId}`),
      meta: useTopic(`explorer:${rootId}:meta`),
    };
  });

  createEffect(
    () =>
      [
        id(),
        props.preferences.showHidden,
        props.preferences.gitDecorations,
      ] as const,
    ([rootId, showHidden, gitDecorations]) => {
      if (!rootId) return;
      const preferences = { showHidden, gitDecorations };
      pending = pending
        .then(async () => {
          if (current !== rootId || !isVisible()) return;
          if (
            appliedPreferences?.showHidden === showHidden &&
            appliedPreferences?.gitDecorations === gitDecorations
          )
            return;
          await commands.explorerSetPreferences(rootId, preferences);
          if (current === rootId) appliedPreferences = preferences;
        })
        .catch((error) => {
          if (current === rootId) reportError(error);
        });
    },
  );

  onCleanup(() => {
    current = undefined;
  });
  const meta = createMemo(() => stores()?.meta.value as Meta | undefined);
  const nodes = createMemo(
    () => (stores()?.tree.value as TreeNodes | undefined) ?? empty,
  );

  return {
    id,
    meta,
    nodes,
    openingError,
    retry: () => retry((value) => value + 1),
    isCurrent: (rootId: string) => current === rootId && untrack(isVisible),
  };
}
