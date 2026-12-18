import type { SearchMatches, SearchResult } from "@/core/searchTarget";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Input } from "@/ui/input";
import {
  ArrowDown01Icon,
  ArrowRight01Icon,
  ArrowUp01Icon,
  Cancel01Icon,
  CancelCircleIcon,
  Search01Icon,
} from "@hugeicons/core-free-icons";
import {
  type ComponentProps,
  createMemo,
  createSignal,
  onSettled,
  Show,
} from "solid-js";

type Option = "caseSensitive" | "wholeWord" | "regexp";

const selectionLimit = "Select all is limited to 1000 matches";

type FindProps = {
  label: string;
  query: string;
  matches?: SearchResult;
  onQuery(value: string): void;
  onNavigate?(backwards: boolean): void;
  onClose(): void;
  registerFocus?(focus: () => void): void;
  editor?: {
    viewport: HTMLElement;
    revealMatch(): void;
    query(): Record<Option, boolean> & { valid: boolean };
    readOnly(): boolean;
    change(patch: Partial<Record<Option, boolean>>): void;
    selectAll(): void;
    matchLine(): number | undefined;
    selectionLimited(): boolean;
    replace(value: string, all: boolean): void;
  };
};

const fieldProps = {
  type: "text",
  autocomplete: "off",
  autocorrect: "off",
  autocapitalize: "off",
  spellcheck: "false",
} as const;

function Action(props: {
  icon: ComponentProps<typeof Icon>["icon"];
  label: string;
  hint?: string;
  expanded?: "true" | "false";
  disabled?: boolean;
  onClick(): void;
}) {
  return (
    <Button
      type="button"
      size="icon-xs"
      variant="ghost"
      title={props.hint ?? props.label}
      aria-label={props.label}
      aria-expanded={props.expanded}
      disabled={props.disabled}
      onClick={props.onClick}
    >
      <Icon icon={props.icon} class="size-4" strokeWidth={1.75} />
    </Button>
  );
}

function describeMatches(result: SearchMatches) {
  if (!result.total) return "No matches";
  const total = `${result.total}${result.truncated ? "+" : ""}`;
  if (result.current) return `${result.current} of ${total}`;
  return `${total} ${result.total === 1 ? "match" : "matches"}`;
}

export function FindBar(props: FindProps) {
  const [expanded, setExpanded] = createSignal(false);
  let replacement = "";
  let bar!: HTMLElement;
  let row!: HTMLDivElement;
  let input!: HTMLInputElement;
  let replaceInput: HTMLInputElement | undefined;
  let composing = false;
  const result = createMemo(() => {
    if (!props.query) return;
    const result = props.matches;
    return result?.query === props.query ? result : undefined;
  });
  const matches = () => {
    const value = result();
    return value && "total" in value ? value : undefined;
  };
  const failed = () => !!result() && !matches();
  const editable = () => props.editor && !props.editor.readOnly();
  const selectionLimited = () => editable() && props.editor?.selectionLimited();
  const invalid = () => !!props.query && props.editor?.query().valid === false;
  const disabled = () => !props.query || invalid() || matches()?.total === 0;
  const status = () => {
    if (invalid()) return "Invalid regex";
    const value = result();
    if (value) {
      if ("failed" in value) return "Failed. Enter to retry";
      const count = describeMatches(value);
      return selectionLimited() ? `${count} · ${selectionLimit}` : count;
    }
    if (props.query && !props.onNavigate) return "Type 2 characters";
    if (props.query && props.onNavigate) {
      if (!props.editor) return "Searching…";
      const line = props.editor.matchLine();
      return line ? `Match on line ${line}` : "Enter to find";
    }
    return "";
  };

  function focus() {
    input.focus({ preventScroll: true });
    input.select();
  }

  function revealFocus(entries?: ResizeObserverEntry[]) {
    const active = bar.ownerDocument.activeElement;
    if (!active || !bar.contains(active)) return;
    if (bar.scrollHeight > bar.clientHeight)
      active.scrollIntoView({ block: "nearest", inline: "nearest" });
    const editor = props.editor;
    if (editor && entries?.some(({ target }) => target === editor.viewport))
      editor.revealMatch();
  }

  onSettled(() => {
    props.registerFocus?.(focus);
    focus();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(revealFocus);
    observer.observe(bar);
    // Wrapping the first row can move Replace even if the bar stays the same size.
    observer.observe(row);
    if (props.editor) observer.observe(props.editor.viewport);
    return () => observer.disconnect();
  });

  function toggleReplace() {
    if (expanded()) input.focus();
    setExpanded((open) => !open);
  }
  function keyDown(event: KeyboardEvent) {
    if (composing || event.isComposing || event.keyCode === 229) return;
    if (event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      props.onClose();
    } else if (
      event.key === "F3" ||
      (event.key === "Enter" && event.target === input)
    ) {
      event.preventDefault();
      if (!disabled()) props.onNavigate?.(event.shiftKey);
    } else if (event.key === "Enter" && event.target === replaceInput) {
      event.preventDefault();
      if (!disabled()) props.editor?.replace(replaceInput.value, false);
    }
  }

  function replaceButton(all: boolean) {
    return (
      <Button
        type="button"
        size="xs"
        variant="secondary"
        disabled={disabled()}
        onClick={() => props.editor?.replace(replacement, all)}
      >
        {all ? "Replace all" : "Replace"}
      </Button>
    );
  }

  function option(key: Option, title: string, text: string) {
    const pressed = () => props.editor?.query()[key];
    return (
      <Button
        type="button"
        variant="ghost"
        size="icon-xs"
        class={key === "wholeWord" && "underline underline-offset-2"}
        title={title}
        aria-label={title}
        aria-pressed={pressed() ? "true" : "false"}
        onClick={() => props.editor?.change({ [key]: !pressed() })}
      >
        {text}
      </Button>
    );
  }

  return (
    <search
      ref={bar}
      data-find-bar={props.editor ? "editor" : "pane"}
      aria-label={props.label}
      onKeyDown={keyDown}
      onFocusIn={() => revealFocus()}
      onFocusOut={(event) => {
        // Disabling a keyboard-activated button drops focus onto the page.
        const button = event.target;
        if (
          button instanceof HTMLButtonElement &&
          button.disabled &&
          !event.relatedTarget
        )
          button
            .closest(".find-row")
            ?.querySelector("input")
            ?.focus({ preventScroll: true });
      }}
      onCompositionStart={() => {
        composing = true;
      }}
      onCompositionEnd={(event) => {
        composing = false;
        if (event.target === input) props.onQuery(input.value);
      }}
      onMouseDown={(event) => {
        if (event.target instanceof Element && event.target.closest("button"))
          event.preventDefault();
      }}
    >
      <div class="find-row" ref={row}>
        <div class="find-query">
          <Show when={editable()}>
            <Action
              icon={expanded() ? ArrowDown01Icon : ArrowRight01Icon}
              label="Toggle replace"
              hint={expanded() ? "Hide replace" : "Show replace"}
              expanded={expanded() ? "true" : "false"}
              onClick={toggleReplace}
            />
          </Show>
          <div class="find-field">
            <Show when={!editable()}>
              <Icon
                icon={Search01Icon}
                class="ml-1 shrink-0 text-muted-foreground"
                size={14}
                strokeWidth={1.75}
              />
            </Show>
            <Input
              {...fieldProps}
              ref={input}
              main-field="true"
              aria-label="Find"
              aria-invalid={invalid() ? "true" : "false"}
              placeholder={props.editor ? "Find" : props.label}
              value={props.query}
              onInput={(event) => {
                if (!composing && !event.isComposing)
                  props.onQuery(event.currentTarget.value);
              }}
            />
            <Show when={props.query}>
              <Action
                icon={CancelCircleIcon}
                label="Clear search"
                onClick={() => {
                  props.onQuery("");
                  input.focus();
                }}
              />
            </Show>
          </div>
        </div>
        <Show when={props.editor}>
          <div class="flex flex-wrap items-center justify-end gap-0.5">
            {option("caseSensitive", "Match case", "Aa")}
            {option("wholeWord", "Match whole word", "ab")}
            {option("regexp", "Use regular expression", ".*")}
          </div>
        </Show>
        <output
          aria-label="Search matches"
          aria-live="polite"
          aria-atomic="true"
          class={[
            selectionLimited() && "order-last basis-full",
            invalid() || failed() || matches()?.total === 0
              ? "text-destructive"
              : "text-muted-foreground",
          ]}
        >
          {status()}
        </output>
        <div class="flex flex-wrap items-center justify-end gap-0.5">
          <Show when={props.onNavigate}>
            <Action
              icon={ArrowUp01Icon}
              label="Previous match"
              hint="Previous match (Shift+Enter)"
              disabled={disabled()}
              onClick={() => props.onNavigate?.(true)}
            />
            <Action
              icon={ArrowDown01Icon}
              label="Next match"
              hint="Next match (Enter)"
              disabled={disabled()}
              onClick={() => props.onNavigate?.(false)}
            />
          </Show>
          <Show when={editable()}>
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              class="text-[11px]"
              title={selectionLimited() ? selectionLimit : "Select all matches"}
              aria-label="Select all matches"
              disabled={disabled() || selectionLimited()}
              onClick={() => props.editor?.selectAll()}
            >
              All
            </Button>
          </Show>
          <span class="mx-0.5 h-4 w-px bg-border @max-[7rem]:hidden" />
          <Action
            icon={Cancel01Icon}
            label="Close search"
            hint="Close search (Escape)"
            onClick={() => props.onClose()}
          />
        </div>
      </div>
      <Show when={editable() && expanded()}>
        <div class="find-row mt-1 @min-[25rem]:pl-7">
          <div class="find-field">
            <Input
              {...fieldProps}
              ref={(element) => {
                replaceInput = element;
                queueMicrotask(() => {
                  if (element.isConnected)
                    element.focus({ preventScroll: true });
                });
              }}
              aria-label="Replace"
              placeholder="Replace"
              value={replacement}
              onInput={(event) => {
                replacement = event.currentTarget.value;
              }}
            />
          </div>
          <div class="flex flex-wrap justify-end gap-1">
            {replaceButton(false)}
            {replaceButton(true)}
          </div>
        </div>
      </Show>
    </search>
  );
}
