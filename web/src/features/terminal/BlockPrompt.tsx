import { commands, type WorkspaceEnv } from "@/core/commands";
import { runScopeHandlers } from "@codemirror/view";
import { IS_MAC, IS_WINDOWS } from "@/core/platform";
import { completeShellPath } from "@/features/terminal/block/lib/completeShellPath";
import type { BlockMode } from "@/features/terminal/block/lib/modeMachine";
import { shellPasteChange } from "@/features/terminal/block/lib/shellPaste";
import {
  createShellEditor,
  shellPlaceholder,
} from "@/features/terminal/block/lib/shellEditorCore";
import { ensureGhosttyBlocks } from "@/features/terminal/ghostty/ghosttyBlockSessions";
import { clipboardShortcut } from "@/features/terminal/ghostty/input/keyRouting";
import {
  hasPendingTerminalCopy,
  type PasteSnapshot,
  terminalPasteSnapshot,
  writeTerminalClipboard,
} from "@/features/terminal/lib/terminalClipboard";
import { toast } from "@/ui/toast";
import {
  copyNativeSelectionForLeaf,
  focusGhosttySession,
  ghosttyCwdForLeaf,
  ghosttySelectionForLeaf,
  interruptGhosttySession,
  queuePromptPaste,
  submitToGhosttySession,
} from "@/features/terminal/ghostty/ghosttySession";
import { focusUntilActive } from "@/features/terminal/ghostty/input/focusRetry";
import { canRestoreTerminalFocus } from "@/features/terminal/ghostty/input/terminalFocus";
import {
  createEffect,
  createMemo,
  createSignal,
  onSettled,
  Show,
} from "solid-js";
import { createTerminalVisualSettings } from "./terminalSettings";

const COMMAND_LIMIT = 2000;

type PromptProps = {
  leafId: number;
  focused: boolean;
  shortcut: string;
  environment?: WorkspaceEnv;
};

function ShellEditor(props: PromptProps & { mode: BlockMode }) {
  let parent!: HTMLDivElement;
  let root!: HTMLDivElement;
  const [editor, setEditor] =
    createSignal<ReturnType<typeof createShellEditor>>();
  const { font, themeRevision } = createTerminalVisualSettings(false);
  const prompt = () => props.mode === "prompt";
  const hint = () => shellPlaceholder(props.shortcut);
  let cancelRetry: (() => void) | undefined;
  function cancelFocusRetry() {
    cancelRetry?.();
    cancelRetry = undefined;
  }
  function focusPrompt(handle: ReturnType<typeof createShellEditor>) {
    cancelFocusRetry();
    if (!props.focused || !prompt()) return;
    handle.focus();
    if (handle.view.hasFocus) return;
    const target = handle.view.contentDOM;
    cancelRetry = focusUntilActive(
      target,
      handle.focus,
      () =>
        target.isConnected &&
        props.focused &&
        prompt() &&
        canRestoreTerminalFocus(props.leafId),
    );
  }
  onSettled(() => {
    const leaf = props.leafId;
    const state = ensureGhosttyBlocks(leaf);
    let available = true;
    let pasteRevision = 0;
    let names: string[] = [];
    void commands
      .historyCommands("", COMMAND_LIMIT)
      .then((value) => {
        if (!available) return;
        // A cold history scan can finish after the first command was accepted.
        names = names.length
          ? [...new Set([...names, ...value])].slice(0, COMMAND_LIMIT)
          : value;
      })
      .catch(() => {});
    const activity = (value: string) => {
      if (state.inputActive === !!value.length) return;
      state.inputActive = !!value.length;
      state.changed();
    };
    const handle = createShellEditor({
      parent,
      fontFamily: font().family,
      fontSize: font().size,
      fontWeight: font().weight,
      placeholderText: hint(),
      environment: {
        windows: () => IS_WINDOWS && props.environment?.kind === "local",
        paths(token, cwd) {
          const env = props.environment;
          const windows = IS_WINDOWS && env?.kind === "local";
          return completeShellPath(
            token,
            cwd,
            windows,
            () => available && props.environment === env,
            (path, hidden) =>
              commands.fsReadDir(path, hidden, null, env ?? null),
          );
        },
      },
      commandNames: () => names,
      getCwd: () => ghosttyCwdForLeaf(leaf),
      suggest: (line) => commands.historySuggest(line).catch(() => null),
      historyList: (query, limit = 200) =>
        commands.historyList(query, limit).catch(() => []),
      onPasteTargetChange: () => {
        pasteRevision++;
      },
      onChange: activity,
      onSubmit(text) {
        if (!submitToGhosttySession(leaf, text)) return false;
        void commands.historyRecord(text).catch(() => {});
        pasteRevision++;
        const first = text.trim().split(/\s+/)[0];
        if (first && !names.includes(first))
          names = [first, ...names.slice(0, COMMAND_LIMIT - 1)];
        return true;
      },
      onInterrupt: () => {
        pasteRevision++;
        interruptGhosttySession(leaf);
      },
      onEscape: () => state.controller?.clearSelection() ?? false,
    });
    handle.setValue(state.draft);
    state.focus = () => focusPrompt(handle);
    const copyText = (text?: string | null) => {
      if (!text) return;
      void writeTerminalClipboard(text).catch(() =>
        toast.error("Could not copy terminal selection", {
          id: "terminal-copy",
        }),
      );
    };
    // Let CodeMirror finish cutting and read the exact payload it wrote.
    // Otherwise an earlier native write can overwrite the browser copy.
    const preserveCopy = (event: ClipboardEvent) => {
      if (!event.defaultPrevented || !hasPendingTerminalCopy()) return;
      copyText(event.clipboardData?.getData("text/plain"));
    };
    // CodeMirror can match Ctrl+Shift+C as Ctrl+C when the layout reports
    // a lowercase key. Handle the terminal copy chord before either keymap.
    const copyShortcut = (event: KeyboardEvent) => {
      if (
        !event.ctrlKey ||
        !event.shiftKey ||
        event.defaultPrevented ||
        event.isComposing ||
        clipboardShortcut(event, { isMac: IS_MAC, isWindows: IS_WINDOWS }) !==
          "copy"
      )
        return false;
      event.preventDefault();
      const selected = handle.copySelection();
      if (selected !== null) copyText(selected);
      else if (!copyNativeSelectionForLeaf(leaf))
        copyText(ghosttySelectionForLeaf(leaf));
      return true;
    };
    state.keyDown = (event) => {
      if (copyShortcut(event)) return true;
      handle.focus();
      return runScopeHandlers(handle.view, event, "editor");
    };
    const { view } = handle;
    const deferPaste = (snapshot: PasteSnapshot) => {
      const revision = pasteRevision;
      const { copiedLines } = handle;
      return queuePromptPaste(leaf, snapshot, (text) => {
        if (
          available &&
          prompt() &&
          props.focused &&
          view.hasFocus &&
          revision === pasteRevision
        )
          view.dispatch(shellPasteChange(view.state, text, copiedLines), {
            userEvent: "input.paste",
            scrollIntoView: true,
          });
      });
    };
    // The terminal input can own focus after a context click. Transfer it
    // when the user asks to paste, never when a delayed clipboard read ends.
    state.paste = (text, source) => {
      if (source !== "voice") handle.focus();
      if ((!source || source === "paste") && deferPaste(text)) return;
      if (typeof text === "string")
        view.dispatch(
          source === "type" || source === "voice"
            ? view.state.replaceSelection(text)
            : shellPasteChange(view.state, text, handle.copiedLines),
          {
            userEvent: source === "type" ? "input.type" : "input.paste",
          },
        );
    };
    const copy = (event: ClipboardEvent) => {
      if (
        event.defaultPrevented ||
        handle.view.state.selection.ranges.some((range) => !range.empty)
      )
        return;
      if (copyNativeSelectionForLeaf(leaf)) {
        event.preventDefault();
        event.stopPropagation();
        return;
      }
      if (!event.clipboardData) return;
      const selection = ghosttySelectionForLeaf(leaf);
      if (selection) {
        event.preventDefault();
        event.clipboardData.setData("text/plain", selection);
      }
    };
    // CodeMirror receives its own paste events when the prompt owns focus.
    const paste = (event: ClipboardEvent) => {
      if (event.defaultPrevented || !prompt()) return;
      const snapshot = terminalPasteSnapshot(
        event.clipboardData?.getData("text/plain"),
      );
      if (snapshot && deferPaste(snapshot)) event.preventDefault();
    };
    const blur = () => {
      pasteRevision++;
    };
    view.contentDOM.addEventListener("paste", paste, true);
    view.contentDOM.addEventListener("blur", blur);
    root.addEventListener("copy", copy, true);
    // Otherwise CodeMirror cuts the entire draft line for an empty selection.
    root.addEventListener("cut", copy, true);
    root.addEventListener("keydown", copyShortcut, true);
    root.addEventListener("copy", preserveCopy);
    root.addEventListener("cut", preserveCopy);
    setEditor(handle);
    return () => {
      available = false;
      cancelFocusRetry();
      root.removeEventListener("cut", preserveCopy);
      root.removeEventListener("copy", preserveCopy);
      root.removeEventListener("keydown", copyShortcut, true);
      root.removeEventListener("cut", copy, true);
      root.removeEventListener("copy", copy, true);
      view.contentDOM.removeEventListener("paste", paste, true);
      view.contentDOM.removeEventListener("blur", blur);
      state.draft = handle.getValue();
      activity(state.draft);
      state.focus = null;
      state.keyDown = null;
      state.paste = null;
      handle.destroy();
    };
  });
  createEffect(
    () => [editor(), prompt(), props.focused, props.leafId] as const,
    ([handle, editable, focused, leafId]) => {
      cancelFocusRetry();
      handle?.setEditable(editable);
      if (!handle || !focused) return;
      const target = handle.view.contentDOM;
      const active = document.activeElement;
      if (
        active instanceof HTMLButtonElement &&
        active.getAttribute("aria-pressed") === "true" &&
        target.closest("[data-ai-input-bar]")?.contains(active)
      )
        active.blur();
      if (editable && canRestoreTerminalFocus(leafId)) focusPrompt(handle);
    },
  );
  createEffect(
    () => [editor(), hint()] as const,
    ([handle, text]) => handle?.setPlaceholder(text),
  );
  createEffect(
    () => [editor(), font(), themeRevision()] as const,
    ([handle, font]) => handle?.retheme(font.family, font.size, font.weight),
  );
  return (
    <div
      ref={root}
      class={["flex items-start gap-2", !prompt() && "opacity-45"]}
    >
      <span
        class="select-none pt-px text-primary/80"
        style={{
          "font-family": font().family,
          "font-size": `${font().size}px`,
          "font-weight": font().weight,
          "line-height": 1.5,
        }}
      >
        ❯
      </span>
      <div
        ref={parent}
        data-shell-prompt={props.leafId}
        class="min-w-0 flex-1"
      />
    </div>
  );
}

function LeafPrompt(props: PromptProps) {
  const [mode, setMode] = createSignal<BlockMode>("plain");
  onSettled(() => {
    const state = ensureGhosttyBlocks(props.leafId);
    const changed = () => setMode(state.getMode());
    changed();
    return state.subscribeMode(changed);
  });
  return (
    <Show
      when={mode() !== "plain"}
      fallback={
        <button
          type="button"
          class="text-sm text-muted-foreground hover:text-foreground"
          onClick={() => focusGhosttySession(props.leafId)}
        >
          Type directly in the terminal
        </button>
      }
    >
      <ShellEditor {...props} mode={mode()} />
    </Show>
  );
}

export default function BlockPrompt(props: PromptProps) {
  const leaf = createMemo(() => ({ id: props.leafId }));
  return (
    <Show when={leaf()} keyed>
      {(selected) => <LeafPrompt {...props} leafId={selected.id} />}
    </Show>
  );
}
