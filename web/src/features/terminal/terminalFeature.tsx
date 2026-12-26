import { reportError } from "@/app/close";
import type { SearchResult } from "@/core/searchTarget";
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
import { ghosttyBlocks } from "@/features/terminal/ghostty/blockSessionRegistry";
import {
  clearGhosttySession,
  ghosttyTakesPaste,
  pasteIntoGhosttySession,
  typeIntoGhosttySession,
  disposeGhosttySession,
  ghosttyPtyIdForLeaf,
} from "@/features/terminal/ghostty/ghosttySession";
import type { TerminalSearchController } from "@/features/terminal/search/TerminalSearchController";
import {
  type Accessor,
  onCleanup,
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
    const [matches, setMatches] = createSignal<SearchResult>();
    let search: TerminalSearchController | undefined;
    let query = "";
    function setQuery(value: string) {
      query = value;
      setMatches(undefined);
      if (query) search?.findNext(query);
      else search?.clearDecorations();
    }
    onCleanup(() => {
      if (search) search.onMatches = undefined;
    });
    const [ptyId, setPtyId] = createSignal<number>();
    let handle: TerminalPaneHandle | null = null;
    const { leafId, tabId } = untrack(() => ({
      leafId: props.leaf.id,
      tabId: props.tab.id,
    }));
    onSettled(() =>
      props.registerCapabilities({
        get ptyId() {
          return ptyId();
        },
        search: {
          kind: "terminal",
          matches,
          setQuery,
          navigate(backwards) {
            if (backwards) search?.findPrevious(query);
            else search?.findNext(query);
          },
          focus: () => handle?.focus(),
        },
        async insertCommand(text) {
          const terminal = handle;
          const stillFocused = () => handle === terminal && !!props.focused;
          if (!terminal || !stillFocused() || !text) return false;
          const blocks = ghosttyBlocks(leafId);
          const blockPrompt = blocks?.getMode() === "prompt";
          // Plain PTY input must not submit the recalled entry or send control keys.
          const checkedText = blockPrompt
            ? text.replace(/[\n\r\t]/g, "")
            : text;
          if (/\p{Cc}/u.test(checkedText)) {
            toast("Cannot insert command", {
              description: blockPrompt
                ? "The command contains terminal control characters."
                : "The shell prompt accepts a single line without control characters.",
            });
            return false;
          }
          if (blockPrompt) {
            if (!blocks.paste) return false;
            blocks.paste(text);
            return true;
          }
          try {
            const inserted = await terminal.writeAtPrompt(text, stillFocused);
            if (!stillFocused()) return false;
            if (inserted) terminal.focus();
            else
              toast("Terminal is busy", {
                description: "Return to the shell prompt to insert a command.",
              });
            return inserted;
          } catch (error) {
            reportError(error);
            return false;
          }
        },
        pasteText: (text) =>
          ghosttyTakesPaste(leafId) && pasteIntoGhosttySession(leafId, text),
        typeText: (text) => typeIntoGhosttySession(leafId, text),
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
        atEnd: () => !!handle?.atEnd(),
        toEnd() {
          handle?.toEnd();
          handle?.focus();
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
        returned={props.leaf.agent}
        dropTarget={drop.target() === leafId}
        registerHandle={(_, next) => {
          handle = next;
        }}
        onPty={setPtyId}
        onSearchReady={(_, controller) => {
          if (search) search.onMatches = undefined;
          search = controller;
          search.onMatches = setMatches;
          if (query && search.snapshot().query !== query) setQuery(query);
        }}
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
