import { reportError } from "@/app/close";
import {
  type CloseTarget,
  commands,
  type SpaceView_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import type { PaneContentRegistry } from "@/features/panes";
import type { BeginEditorNavigation } from "@/features/panes";
import { toast } from "@/ui/toast";
import { quotePathArg, shellDialect } from "@/core/shellQuote";
import { ghosttyBlocks } from "@/features/terminal/ghostty/ghosttyBlockSessions";
import {
  clearGhosttySession,
  disposeGhosttySession,
  ghosttyPtyIdForLeaf,
} from "@/features/terminal/ghostty/ghosttySession";
import type { TerminalSearchController } from "@/features/terminal/search/TerminalSearchController";
import {
  type Accessor,
  createSignal,
  Loading,
  lazy,
  onSettled,
  untrack,
} from "solid-js";
import { createAgentGroupLauncher } from "./launchAgentGroup";
import { TerminalPane, type TerminalPaneHandle } from "./TerminalPane";
import { createTerminalFileDrop } from "./terminalFileDrop";

const BlockPrompt = lazy(() => import("./BlockPrompt"));
const decorations = {
  matchBackground: "#515c6a",
  activeMatchBackground: "#d18616",
  matchOverviewRuler: "#d18616",
  activeMatchColorOverviewRuler: "#d18616",
};

export function createTerminalFeature(options: {
  space: Accessor<SpaceView_Serialize | undefined>;
  spaceId: Accessor<string | undefined>;
  environment: Accessor<WorkspaceEnv | undefined>;
  close(target: CloseTarget): void;
  beginEditorNavigation: BeginEditorNavigation;
  attach?(text: string): void;
  toggleAssistant(): void;
}) {
  const drop = createTerminalFileDrop();
  const launch = createAgentGroupLauncher(options.space, options.spaceId);
  const Terminal: NonNullable<PaneContentRegistry["terminal"]> = (props) => {
    const [search, setSearch] = createSignal<TerminalSearchController>();
    let handle: TerminalPaneHandle | null = null;
    const { leafId, tabId } = untrack(() => ({
      leafId: props.leaf.id,
      tabId: props.tab.id,
    }));
    const searchTarget = {
      kind: "terminal" as const,
      setQuery(query: string) {
        if (query)
          search()?.findNext(query, { incremental: true, decorations });
        else search()?.clearDecorations();
      },
      clearQuery: () => search()?.clearDecorations(),
      findNext: (query: string) => search()?.findNext(query, { decorations }),
      findPrevious: (query: string) =>
        search()?.findPrevious(query, { decorations }),
      focus: () => handle?.focus(),
    };
    onSettled(() =>
      props.registerCapabilities({
        get search() {
          return search() && searchTarget;
        },
        async submit(text) {
          const terminal = handle;
          const stillFocused = () =>
            handle === terminal && props.focused && !props.tab.private;
          if (!terminal || !stillFocused() || !text.trim()) return;
          if (/\p{Cc}/u.test(text.replace(/[\n\r\t]/g, "")))
            throw new Error(
              "The command contains terminal control characters.",
            );
          if (await terminal.submitAtPrompt(text, stillFocused))
            terminal.focus();
          else if (stillFocused())
            throw new Error("Return to the shell prompt to run this command.");
        },
        insertCommand(text) {
          const terminal = handle;
          const stillFocused = () => handle === terminal && !!props.focused;
          if (!terminal || !stillFocused() || !text) return;
          const blocks = ghosttyBlocks(leafId);
          const blockPrompt = blocks?.getMode() === "prompt";
          // Plain PTY input must not submit the recalled entry or send control keys.
          const checkedText = blockPrompt
            ? text.replace(/[\n\r\t]/g, "")
            : text;
          if (/\p{Cc}/u.test(checkedText)) {
            toast("Cannot insert this history entry", {
              description: blockPrompt
                ? "The entry contains terminal control characters."
                : "The shell prompt accepts single-line history without control characters.",
            });
            return;
          }
          if (blockPrompt) {
            blocks.paste?.(text);
            return;
          }
          void terminal
            .writeAtPrompt(text, stillFocused)
            .then((inserted) => {
              if (!stillFocused()) return;
              if (inserted) terminal.focus();
              else
                toast("Terminal is busy", {
                  description:
                    "Return to the shell prompt to recall a command.",
                });
            })
            .catch(reportError);
        },
        clear: () => {
          clearGhosttySession(leafId);
        },
        get toggleInput() {
          return props.tab.blocks ? options.toggleAssistant : undefined;
        },
        get navigateBlocks() {
          return props.tab.blocks
            ? (direction: -1 | 1) => {
                ghosttyBlocks(leafId)?.controller?.navigate(direction);
              }
            : undefined;
        },
        selection: () => handle?.getSelection() ?? null,
        async cd(path) {
          const terminal = handle;
          const id = ghosttyPtyIdForLeaf(leafId);
          if (!terminal || id === null) return;
          const dialect = shellDialect(await commands.ptySessionShell(id));
          if (
            handle !== terminal ||
            !props.focused ||
            ghosttyPtyIdForLeaf(leafId) !== id
          )
            return;
          if (!dialect)
            throw new Error(
              "Directory navigation is unavailable for this shell.",
            );
          const command = `cd${dialect === "cmd" ? " /d" : ""} ${quotePathArg(path, dialect)}\r`;
          if (await terminal.writeAtPrompt(command)) terminal.focus();
          else
            toast("Terminal is busy", {
              description:
                "Open a new tab to go there, or exit the running program.",
            });
        },
      }),
    );
    return (
      <TerminalPane
        leafId={leafId}
        tabId={tabId}
        visible={props.visible}
        focused={props.focused}
        blocks={props.tab.blocks}
        initialCwd={props.leaf.cwd ?? props.tab.cwd ?? undefined}
        dropTarget={drop.target() === leafId}
        registerHandle={(_, next) => {
          handle = next;
        }}
        onSearchReady={(_, controller) => setSearch(controller)}
        onCwd={(_, cwd) => {
          void commands
            .workspacePane(tabId, { kind: "setCwd", leafId, cwd })
            .catch(reportError);
        }}
        onExit={() => options.close({ kind: "exitedLeaf", leafId })}
        onAttachToChat={options.attach}
        beginEditorNavigation={options.beginEditorNavigation}
      />
    );
  };

  return {
    Terminal,
    launch,
    pathDrop: drop,
    dispose(leaves: readonly number[]) {
      for (const leaf of leaves) disposeGhosttySession(leaf);
    },
    Prompt(props: { leafId: number; focused: boolean; shortcut: string }) {
      return (
        <Loading>
          <BlockPrompt {...props} environment={options.environment()} />
        </Loading>
      );
    },
  };
}
