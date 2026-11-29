import { createCloseController, reportError } from "@/app/close";
import {
  type AgentEntity,
  type AgentFocus_Deserialize,
  type AgentNotification,
  commands,
  type PaneNode,
  type Tab,
} from "@/core/commands";
import { listenForAgentNotificationEffects } from "@/features/agents/notificationEffects";
import { paneLeafIds } from "@/features/panes/PaneTree";
import { toast } from "@/ui/toast";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { createEffect, createMemo, createSignal, onSettled } from "solid-js";

type Options = {
  disposeLeaves?(ids: number[]): void;
  activeTab: () => Tab | null | undefined;
  root: () => string | null | undefined;
  agents: () => Readonly<Record<string, AgentEntity | undefined>> | undefined;
  assistantVisible: () => boolean;
  visiblePaneIds?: () => readonly number[] | undefined;
  activateAgent: (notification: AgentNotification) => void | Promise<void>;
};

function paneCwd(node: PaneNode, id: number): string | null | undefined {
  if (node.kind === "leaf") return node.id === id ? node.cwd : undefined;
  for (const child of node.children) {
    const cwd = paneCwd(child, id);
    if (cwd !== undefined) return cwd;
  }
}

function basename(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? "/";
}

function windowTitle(
  tab: Tab | null | undefined,
  root: string | null | undefined,
) {
  const project = root ? basename(root) : "";
  const cwd =
    tab?.kind === "terminal"
      ? (paneCwd(tab.tree, tab.activeLeafId) ?? tab.cwd)
      : null;
  const label = cwd ? basename(cwd) : tab?.title;
  return project && label && project !== label
    ? `${project} — ${label}`
    : project || label || "Terax";
}

function sameIds(a: readonly number[], b: readonly number[]) {
  return a.length === b.length && a.every((id, index) => id === b[index]);
}

export function createWindowLifecycle(options: Options) {
  const native = isTauri() ? getCurrentWindow() : undefined;
  const [windowFocused, setWindowFocused] = createSignal(document.hasFocus());
  const [documentVisible, setDocumentVisible] = createSignal(!document.hidden);
  const [deliveryReady, setDeliveryReady] = createSignal(false);
  const focused = createMemo(() => windowFocused() && documentVisible());
  let forceClosing = false;
  const close = createCloseController(
    async () => {
      forceClosing = true;
      try {
        await native?.close();
      } catch (error) {
        forceClosing = false;
        throw error;
      }
    },
    !!native,
    options.disposeLeaves,
  );
  let disposed = false;
  let queuedFocus: AgentFocus_Deserialize | undefined;
  let sendingFocus = false;

  function log(error: unknown) {
    if (!disposed) console.error(error);
  }

  async function publishFocus(next: AgentFocus_Deserialize) {
    queuedFocus = next;
    if (sendingFocus) return;
    sendingFocus = true;
    try {
      while (queuedFocus && !disposed) {
        const focus = queuedFocus;
        queuedFocus = undefined;
        await commands.agentFocus(focus).catch(log);
      }
    } finally {
      sendingFocus = false;
    }
  }

  const visible = createMemo(
    () => {
      const tab = options.activeTab();
      if (!documentVisible() || tab?.kind !== "terminal") return [];
      const leaves = paneLeafIds(tab.tree);
      const presented = options.visiblePaneIds?.();
      return presented
        ? leaves.filter((leaf) => presented.includes(leaf))
        : leaves;
    },
    { equals: sameIds },
  );

  const focusFacts = createMemo(
    () => {
      const tab = options.activeTab();
      const active = tab?.kind === "terminal" ? tab.activeLeafId : null;
      const leaves = visible();
      return {
        windowFocused: focused(),
        visibleLeaves: leaves,
        focusedLeaf: active !== null && leaves.includes(active) ? active : null,
        assistantVisible: documentVisible() && options.assistantVisible(),
      };
    },
    {
      equals: (previous, next) =>
        previous.windowFocused === next.windowFocused &&
        previous.visibleLeaves === next.visibleLeaves &&
        previous.focusedLeaf === next.focusedLeaf &&
        previous.assistantVisible === next.assistantVisible,
    },
  );
  createEffect(
    () => (deliveryReady() ? focusFacts() : null),
    (facts) => {
      if (facts) void publishFocus(facts);
    },
  );

  const acknowledged = createMemo(
    () => {
      if (!focused()) return [];
      const leaves = new Set(visible());
      if (!leaves.size) return [];
      const ids = new Set<number>();
      for (const entity of Object.values(options.agents() ?? {})) {
        if (
          entity?.ptyId != null &&
          entity.leafId != null &&
          leaves.has(entity.leafId) &&
          (entity.activity === "attention" || entity.activity === "finished")
        )
          ids.add(entity.ptyId);
      }
      return Array.from(ids).sort((a, b) => a - b);
    },
    { equals: sameIds },
  );
  createEffect(acknowledged, (ptyIds) => {
    if (native && ptyIds.length)
      void commands.agentAcknowledge({ kind: "activity", ptyIds }).catch(log);
  });

  const title = createMemo(() =>
    windowTitle(options.activeTab(), options.root()),
  );
  createEffect(title, (value) => {
    document.title = value;
    void native?.setTitle(value).catch(log);
  });

  onSettled(() => {
    if (!native) return;
    const listeners: Array<() => void> = [];
    const trackListener = (
      subscription: Promise<() => void>,
      ready?: () => void,
    ) => {
      void subscription
        .then((unlisten) => {
          if (disposed) {
            unlisten();
            return;
          }
          listeners.push(unlisten);
          ready?.();
        })
        .catch(log);
    };

    trackListener(
      native.onCloseRequested((event) => {
        if (disposed || forceClosing) return;
        event.preventDefault();
        void close.request({ kind: "window" });
      }),
    );

    let flushing = false;
    const flush = () => {
      if (flushing || disposed) return;
      flushing = true;
      void commands
        .workspaceFlush()
        .catch(log)
        .finally(() => {
          flushing = false;
        });
    };
    let focusEvent = false;
    trackListener(
      native.onFocusChanged(({ payload }) => {
        if (disposed) return;
        focusEvent = true;
        setWindowFocused(payload);
        if (!payload) flush();
      }),
      () => {
        void native
          .isFocused()
          .then((value) => {
            if (!focusEvent && !disposed) setWindowFocused(value);
          })
          .catch(log);
      },
    );

    const onVisibility = () => {
      setDocumentVisible(!document.hidden);
      if (document.hidden) flush();
    };
    window.addEventListener("blur", flush);
    document.addEventListener("visibilitychange", onVisibility);

    trackListener(
      listenForAgentNotificationEffects((notification) => {
        if (disposed) return;
        toast(notification.title, {
          id: notification.id,
          description: notification.body ?? undefined,
          action: {
            label: "Open",
            onClick: () => {
              if (!disposed)
                void Promise.resolve()
                  .then(() => options.activateAgent(notification))
                  .catch(reportError);
            },
          },
          duration: 6000,
        });
      }),
      () => setDeliveryReady(true),
    );

    return () => {
      disposed = true;
      close.dispose();
      window.removeEventListener("blur", flush);
      document.removeEventListener("visibilitychange", onVisibility);
      for (const unlisten of listeners) unlisten();
    };
  });

  return { close, focused };
}
