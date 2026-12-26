import type { PaneNode, Tab } from "@/core/commands";
import type {
  PaneCapabilities,
  PaneRuntime,
} from "@/features/panes/paneRuntime";
import { dynamic } from "@solidjs/web";
import { Button } from "@/ui/button";
import { type Component, Errored } from "solid-js";

export type TerminalTab = Extract<Tab, { kind: "terminal" }>;
export type PaneLeaf = Extract<PaneNode, { kind: "leaf" }>;
type TerminalPathDrop = {
  updateTarget(x: number, y: number): boolean;
  dropPath(paths: string[], x: number, y: number): boolean;
  clearTarget(): void;
};

type AuxiliaryKind = "chat" | "explorer" | "source-control" | "agents";
type PaneKind = Tab["kind"] | AuxiliaryKind;

export type PaneContentData<K extends PaneKind = PaneKind> =
  K extends "terminal"
    ? {
        kind: K;
        tab: TerminalTab;
        leaf: PaneLeaf;
        visible: boolean;
        focused: boolean;
      }
    : K extends "chat"
      ? {
          kind: K;
          visible: boolean;
          attachment?: string;
          consumeAttachment?(): void;
        }
      : K extends "explorer"
        ? {
            kind: K;
            visible: boolean;
            pathDrop?: TerminalPathDrop;
            registerSearch?(focus: () => void): () => void;
          }
        : K extends AuxiliaryKind
          ? { kind: K; visible: boolean }
          : {
              kind: K;
              tab: Extract<Tab, { kind: K }>;
              visible: boolean;
              focused?: boolean;
            };

export type PaneContentProps<K extends PaneKind = PaneKind> =
  K extends keyof PaneCapabilities
    ? PaneContentData<K> & {
        registerCapabilities(capabilities: PaneCapabilities[K]): () => void;
      }
    : PaneContentData<K>;

export type PaneContentRegistry = {
  [K in PaneKind]?: Component<PaneContentProps<K>>;
};

const LABELS: Record<PaneKind, string> = {
  terminal: "Terminal",
  editor: "Editor",
  preview: "Preview",
  markdown: "Markdown preview",
  "ai-diff": "AI diff",
  "git-diff": "Git diff",
  "git-history": "Git history",
  "git-commit-file": "Commit file",
  chat: "Chat",
  explorer: "Explorer",
  "source-control": "Source control",
  agents: "Agents",
};

function Placeholder(props: PaneContentData) {
  return (
    <div
      data-pane-placeholder={props.kind}
      class="grid h-full w-full place-items-center text-xs text-muted-foreground"
    >
      {LABELS[props.kind]}
    </div>
  );
}

export function PaneContent(props: {
  content: PaneContentData;
  registry?: PaneContentRegistry;
  runtime?: PaneRuntime;
}) {
  const Content = dynamic(() => {
    // The selected renderer receives the matching variant of the same union.
    return (props.registry?.[props.content.kind] ?? Placeholder) as Component<
      PaneContentData & {
        registerCapabilities: typeof registerCapabilities;
      }
    >;
  });
  function registerCapabilities(
    capabilities: PaneCapabilities[keyof PaneCapabilities],
  ) {
    const { runtime } = props;
    const kind = props.content.kind;
    if (
      !runtime ||
      (kind !== "terminal" &&
        kind !== "editor" &&
        kind !== "git-history" &&
        kind !== "ai-diff" &&
        kind !== "git-diff" &&
        kind !== "git-commit-file")
    )
      return () => {};
    const scope = () => {
      const content = props.content;
      if (content.kind !== kind || !content.visible) return;
      return {
        tabId: content.tab.id,
        leafId: content.kind === "terminal" ? content.leaf.id : undefined,
      };
    };
    // The renderer's kind selects the matching capability interface in PaneContentProps.
    return runtime.register({ kind, scope, capabilities } as Parameters<
      PaneRuntime["register"]
    >[0]);
  }
  return (
    <Errored
      fallback={(reason, retry) => (
        <div
          role="alert"
          class="flex h-full flex-col items-center justify-center gap-2 p-4 text-sm"
        >
          <p class="font-medium text-destructive">
            {LABELS[props.content.kind]} could not be displayed
          </p>
          <p class="max-w-full break-words text-xs text-muted-foreground">
            {String(reason())}
          </p>
          <Button size="xs" variant="outline" onClick={retry}>
            Retry
          </Button>
        </div>
      )}
    >
      <Content {...props.content} registerCapabilities={registerCapabilities} />
    </Errored>
  );
}
