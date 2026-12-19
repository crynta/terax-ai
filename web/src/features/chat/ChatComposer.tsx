import type { Attachment, WorkspaceEnv } from "@/core/commands";
import { checkReadable } from "@/core/pathReadPolicy";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import {
  Add01Icon,
  ArrowUp01Icon,
  Cancel01Icon,
} from "@hugeicons/core-free-icons";
import { type JSX, Portal } from "@solidjs/web";
import {
  createEffect,
  createSignal,
  createUniqueId,
  For,
  Loading,
  lazy,
  onCleanup,
  Show,
} from "solid-js";
import { composerTrigger, createComposerPicker } from "./composerPicker";
import type { ProviderId } from "./config";

const VoiceInput = lazy(() => import("./VoiceInput"));

import { type ModelChoice, ModelPicker } from "./ModelPicker";

export interface Draft {
  text: string;
  paths: string[];
  attachments: Attachment[];
}

const MAX_IMAGE_BYTES = 8 * 1024 * 1024;
const MAX_DATA_URL_BYTES = Math.ceil((MAX_IMAGE_BYTES * 4) / 3) + 128;
const MAX_TEXT_BYTES = 200_000;
const TEXT_EXTENSIONS =
  /(?:^Dockerfile$|\.(?:txt|md|json|ya?ml|toml|sh|zsh|bash|py|jsx?|tsx?|rs|go|java|c|cpp|h|hpp|html|css|csv|log|config|conf|ini|dockerfile)$)/i;
const ACCEPTED_FILES =
  "image/png,image/jpeg,image/gif,image/webp,image/bmp,image/avif,text/*,.txt,.md,.json,.yaml,.yml,.toml,.sh,.zsh,.bash,.py,.js,.jsx,.ts,.tsx,.rs,.go,.java,.c,.cpp,.h,.hpp,.html,.css,.csv,.log,.config,.conf,.ini,.dockerfile";
const IMAGE_MIME = /^image\/(?:png|jpeg|gif|webp|bmp|avif)$/i;

export function ChatComposer(props: {
  sessionId: string | null;
  draft: Draft;
  workspaceRoot?: string | null;
  workspace?: WorkspaceEnv | null;
  busy: boolean;
  cancelPending: boolean;
  enabled: boolean;
  modelId: string;
  models: ModelChoice[];
  favoriteModelIds: readonly string[];
  recentModelIds: readonly string[];
  controlsHost?: HTMLElement;
  providerAvailable?: (provider: ProviderId) => boolean;
  planMode: boolean;
  pendingEdits: number;
  onDraft: (draft: Draft) => void;
  onModel: (modelId: string) => void;
  onFavoriteModel: (modelId: string) => void;
  onPlanMode: (enabled: boolean) => void;
  onReview: () => void;
  onSettings: () => void;
  onSubmit: () => void;
  onCancel: () => void;
  onError: (error: unknown) => void;
}) {
  const id = createUniqueId();
  const listId = `${id}-suggestions`;
  let fileInput!: HTMLInputElement;
  let textarea!: HTMLTextAreaElement;
  let suggestions: HTMLDivElement | undefined;
  const picker = createComposerPicker(
    () => props.workspaceRoot,
    () => props.workspace,
  );
  const activeIndex = () => (picker.canAccept() ? picker.index() : -1);
  let dismissed: ReturnType<typeof composerTrigger>;
  const updatePicker = () => {
    const trigger =
      textarea.selectionStart === textarea.selectionEnd
        ? composerTrigger(textarea.value, textarea.selectionStart)
        : undefined;
    if (
      trigger &&
      dismissed &&
      trigger.kind === dismissed.kind &&
      trigger.start === dismissed.start &&
      trigger.end === dismissed.end &&
      trigger.query === dismissed.query
    )
      return;
    dismissed = undefined;
    picker.setTrigger(trigger);
  };
  let completing = false;
  function replaceTrigger(token: string, path?: string) {
    const match = picker.trigger();
    if (!match) return;
    const draft = props.draft;
    const after = draft.text.slice(match.end);
    const replacement = token && !/^\s/.test(after) ? `${token} ` : token;
    // Native insertion puts the completion on the textarea's undo stack.
    const doc = textarea.ownerDocument;
    let inserted = false;
    if (token && doc.activeElement === textarea) {
      textarea.setSelectionRange(match.start, match.end);
      completing = true;
      try {
        inserted = doc.execCommand?.("insertText", false, replacement);
      } finally {
        completing = false;
      }
    }
    if (!inserted)
      textarea.setRangeText(replacement, match.start, match.end, "end");
    dismissed = composerTrigger(textarea.value, textarea.selectionStart);
    props.onDraft({
      ...draft,
      text: textarea.value,
      paths:
        path && !draft.paths.includes(path)
          ? [...draft.paths, path]
          : draft.paths,
    });
    picker.setTrigger(undefined);
  }
  function pick(index: number) {
    if (!picker.canAccept()) return;
    const item = picker.choices()[index];
    if (item) replaceTrigger(item.path ? "" : item.token, item.path);
  }
  const [attachmentBusy, setAttachmentBusy] = createSignal(false);
  let disposed = false;
  let pasteTask: ReturnType<typeof setTimeout> | undefined;
  // Keep Enter from submitting or accepting a suggestion during the paste
  // event sequence. The next turn can submit immediately.
  const markPaste = () => {
    if (pasteTask !== undefined) return;
    pasteTask = setTimeout(() => {
      pasteTask = undefined;
    }, 0);
  };
  onCleanup(() => {
    disposed = true;
    clearTimeout(pasteTask);
  });
  if (!globalThis.CSS?.supports?.("field-sizing", "content")) {
    createEffect(
      () => props.draft.text,
      () => {
        textarea.style.height = "auto";
        textarea.style.height = `${Math.min(textarea.scrollHeight, 160)}px`;
      },
    );
  }
  createEffect(
    () => props.busy,
    (busy, previous) => {
      if (!busy && previous && props.sessionId) textarea.focus();
    },
  );
  const submit = (event: Event) => {
    event.preventDefault();
    if (!canSubmit()) return;
    picker.setTrigger(undefined);
    textarea.focus();
    const plan = /^[#/]plan(?:\s+(off|exit))?$/i.exec(props.draft.text.trim());
    if (plan) {
      props.onPlanMode(plan[1] ? false : !props.planMode);
      props.onDraft({ ...props.draft, text: "" });
      return;
    }
    props.onSubmit();
  };
  const canSubmit = () =>
    props.enabled &&
    !props.busy &&
    !attachmentBusy() &&
    Boolean(
      props.draft.text.trim() ||
        props.draft.paths.length ||
        props.draft.attachments.length,
    );
  const collectFiles = async (files: FileList | File[]) => {
    if (attachmentBusy()) return;
    const existing = props.draft.attachments.reduce(
      (total, item) =>
        total + (item.kind === "image" ? item.url.length : item.text.length),
      0,
    );
    const selected = Array.from(files);
    const projected = selected.reduce(
      (total, file) =>
        total +
        (IMAGE_MIME.test(file.type)
          ? Math.ceil((file.size * 4) / 3) + 128
          : file.size),
      existing,
    );
    if (projected > MAX_DATA_URL_BYTES) {
      props.onError(new Error("Attachments exceed the size limit."));
      return;
    }
    setAttachmentBusy(true);
    try {
      const results = await Promise.allSettled(selected.map(readAttachment));
      if (disposed) return;
      const accepted = results.flatMap((result) =>
        result.status === "fulfilled" ? [result.value] : [],
      );
      const failure = results.find((result) => result.status === "rejected");
      if (failure) props.onError(failure.reason);
      if (accepted.length)
        props.onDraft({
          ...props.draft,
          attachments: [...props.draft.attachments, ...accepted],
        });
    } finally {
      if (!disposed) setAttachmentBusy(false);
    }
  };
  const paste: JSX.EventHandler<HTMLTextAreaElement, ClipboardEvent> = (
    event,
  ) => {
    markPaste();
    const images = Array.from(event.clipboardData?.files ?? []).filter((file) =>
      IMAGE_MIME.test(file.type),
    );
    if (!images.length || props.busy || attachmentBusy()) return;
    event.preventDefault();
    void collectFiles(images);
  };
  return (
    <form
      id={id}
      onSubmit={submit}
      class="relative m-2 space-y-1.5 rounded-xl border border-border/60 bg-background p-2"
    >
      <Show when={props.planMode || props.pendingEdits}>
        <div class="flex items-center gap-1.5 px-1 text-[11px] text-muted-foreground">
          <Show when={props.planMode}>
            <span class="rounded px-1 font-medium text-foreground">
              Plan mode
            </span>
          </Show>
          <Show when={props.pendingEdits}>
            <Button
              type="button"
              size="xs"
              variant="ghost"
              onClick={props.onReview}
            >
              Review {props.pendingEdits}{" "}
              {props.pendingEdits === 1 ? "change" : "changes"}
            </Button>
          </Show>
        </div>
      </Show>
      <Show when={props.draft.paths.length || props.draft.attachments.length}>
        <div class="flex flex-wrap gap-1 px-1">
          <For each={props.draft.paths}>
            {(path) => (
              <Chip
                label={path}
                onRemove={() =>
                  props.onDraft({
                    ...props.draft,
                    paths: props.draft.paths.filter((value) => value !== path),
                  })
                }
              />
            )}
          </For>
          <For each={props.draft.attachments}>
            {(item) => (
              <Chip
                label={
                  item.kind === "selection"
                    ? `${item.source} selection`
                    : item.name
                }
                onRemove={() =>
                  props.onDraft({
                    ...props.draft,
                    attachments: props.draft.attachments.filter(
                      (value) => value !== item,
                    ),
                  })
                }
              />
            )}
          </For>
        </div>
      </Show>
      <Show when={picker.trigger()}>
        <div
          ref={(element) => {
            suggestions = element;
          }}
          id={listId}
          role="listbox"
          aria-label="Prompt suggestions"
          aria-busy={picker.searching() ? "true" : "false"}
          class="absolute bottom-full left-0 z-20 mb-1 max-h-60 min-w-56 overflow-auto rounded-lg border border-border bg-popover p-1 shadow-lg"
        >
          <Show
            when={picker.choices().length}
            fallback={
              <p class="px-2 py-1 text-xs text-muted-foreground" role="status">
                {picker.trigger()?.kind === "@"
                  ? picker.searching()
                    ? "Searching files…"
                    : "No files found."
                  : "No matching commands or snippets."}
              </p>
            }
          >
            <For each={picker.choices()}>
              {(item, i) => (
                <button
                  type="button"
                  id={`${listId}-${i()}`}
                  tabindex="-1"
                  role="option"
                  disabled={!picker.canAccept()}
                  aria-selected={i() === activeIndex() ? "true" : "false"}
                  class={`block w-full truncate rounded px-2 py-1 text-left text-xs disabled:opacity-50 ${i() === activeIndex() ? "bg-accent" : ""}`}
                  onPointerDown={(e) => e.preventDefault()}
                  onPointerMove={() => {
                    if (picker.canAccept()) picker.setIndex(i());
                  }}
                  onClick={() => pick(i())}
                >
                  {item.path ? item.label : `${item.token} · ${item.label}`}
                </button>
              )}
            </For>
          </Show>
        </div>
      </Show>
      <textarea
        ref={textarea}
        aria-controls={picker.trigger() ? listId : undefined}
        aria-activedescendant={
          picker.trigger() && picker.choices()[activeIndex()]
            ? `${listId}-${activeIndex()}`
            : undefined
        }
        onClick={updatePicker}
        onSelect={updatePicker}
        onKeyUp={(event) => {
          if (
            !event.isComposing &&
            [
              "ArrowLeft",
              "ArrowRight",
              "ArrowUp",
              "ArrowDown",
              "Home",
              "End",
              "PageUp",
              "PageDown",
            ].includes(event.key)
          )
            updatePicker();
        }}
        onBlur={() => picker.setTrigger(undefined)}
        aria-label="Message"
        placeholder="Ask Terax anything   -   # for snippets and commands, @ for files"
        rows={1}
        value={props.draft.text}
        onInput={(event) => {
          if (completing) return;
          props.onDraft({ ...props.draft, text: event.currentTarget.value });
          dismissed = undefined;
          updatePicker();
          if (event.inputType === "insertFromPaste") markPaste();
        }}
        onPaste={paste}
        onBeforeInput={(event) => {
          if (event.inputType === "insertFromPaste") markPaste();
        }}
        onKeyDown={(event) => {
          if (
            event.defaultPrevented ||
            event.isComposing ||
            event.keyCode === 229
          )
            return;
          const plain =
            !event.shiftKey &&
            !event.ctrlKey &&
            !event.metaKey &&
            !event.altKey;
          const enter =
            plain && event.key === "Enter" && pasteTask === undefined;
          const count = picker.choices().length;
          const match = picker.trigger();
          if (match) {
            if (
              count &&
              (event.key === "ArrowDown" || event.key === "ArrowUp")
            ) {
              event.preventDefault();
              if (picker.canAccept()) {
                const next =
                  (picker.index() +
                    (event.key === "ArrowDown" ? 1 : count - 1)) %
                  count;
                picker.setIndex(next);
                suggestions
                  ?.querySelectorAll('[role="option"]')
                  [next]?.scrollIntoView?.({ block: "nearest" });
              }
              return;
            }
            if (event.key === "Escape") {
              event.preventDefault();
              dismissed = match;
              if (match.kind === "@") replaceTrigger("");
              else picker.setTrigger(undefined);
              return;
            }
            const tab = plain && event.key === "Tab";
            if ((count && (tab || enter)) || (enter && picker.searching())) {
              event.preventDefault();
              pick(picker.index());
              return;
            }
          }
          if (enter) submit(event);
        }}
        class="field-sizing-content max-h-40 min-h-5 w-full resize-none bg-transparent px-1 text-[13px] leading-relaxed outline-none placeholder:text-muted-foreground/60"
      />
      <Show when={props.controlsHost} fallback={<Controls />}>
        {(host) => (
          <Portal mount={host()}>
            <Controls />
          </Portal>
        )}
      </Show>
    </form>
  );

  function Controls() {
    return (
      <div class="flex items-center gap-1">
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          title="Attach files"
          aria-label="Attach files"
          disabled={props.busy || attachmentBusy()}
          onClick={() => fileInput.click()}
        >
          <Icon icon={Add01Icon} size={13} strokeWidth={1.75} />
        </Button>
        <input
          type="file"
          accept={ACCEPTED_FILES}
          multiple
          ref={fileInput}
          class="hidden"
          onChange={(event) => {
            if (event.currentTarget.files?.length)
              void collectFiles(event.currentTarget.files);
            event.currentTarget.value = "";
          }}
        />
        <label class="flex items-center gap-1 rounded px-1 text-[10.5px] text-muted-foreground">
          <input
            type="checkbox"
            checked={props.planMode}
            disabled={props.busy}
            onChange={(event) => props.onPlanMode(event.currentTarget.checked)}
          />
          Plan
        </label>
        <ModelPicker
          models={props.models}
          selected={props.modelId}
          favorites={props.favoriteModelIds}
          recent={props.recentModelIds}
          onSelect={props.onModel}
          onFavorite={props.onFavoriteModel}
          onSettings={props.onSettings}
          providerAvailable={props.providerAvailable}
        />
        <Loading>
          <VoiceInput
            sessionId={props.sessionId}
            enabled={props.enabled && !props.busy}
            onResult={(text) => {
              const draft = props.draft;
              const separator =
                draft.text && !/\s$/.test(draft.text) ? " " : "";
              props.onDraft({ ...draft, text: draft.text + separator + text });
            }}
            onError={(error) => props.onError(error)}
          />
        </Loading>
        <Show
          when={props.busy}
          fallback={
            <Button
              type="submit"
              form={id}
              size="icon-xs"
              aria-label="Send"
              title="Send"
              disabled={!canSubmit()}
            >
              <Icon icon={ArrowUp01Icon} size={14} strokeWidth={2} />
            </Button>
          }
        >
          <Button
            type="button"
            size="icon-xs"
            aria-label="Stop"
            title="Stop"
            disabled={props.cancelPending}
            onClick={props.onCancel}
          >
            <span
              aria-hidden="true"
              class="size-2.5 rounded-[2px] bg-current"
            />
          </Button>
        </Show>
      </div>
    );
  }
}

function Chip(props: { label: string; onRemove: () => void }) {
  return (
    <span class="inline-flex min-w-0 items-center gap-1 rounded-md border border-border/60 bg-muted/40 px-1.5 text-[10.5px] text-muted-foreground">
      <span class="max-w-36 truncate" title={props.label}>
        {props.label}
      </span>
      <button
        type="button"
        title={`Remove ${props.label}`}
        aria-label={`Remove ${props.label}`}
        onClick={props.onRemove}
      >
        <Icon icon={Cancel01Icon} size={10} strokeWidth={2} />
      </button>
    </span>
  );
}

async function readAttachment(file: File): Promise<Attachment> {
  const allowed = checkReadable(file.webkitRelativePath || file.name);
  if (!allowed.ok) throw new Error(allowed.reason);
  if (!IMAGE_MIME.test(file.type)) {
    if (
      (!file.type.startsWith("text/") && !TEXT_EXTENSIONS.test(file.name)) ||
      file.size > MAX_TEXT_BYTES
    )
      throw new Error(
        `Cannot attach ${file.name}. Choose an image or a text file up to 200 KB.`,
      );
    const text = await file.text();
    if (text.includes("\0"))
      throw new Error(`Cannot attach binary file ${file.name}.`);
    return {
      kind: "text",
      name: file.name,
      mediaType: file.type || "text/plain",
      text,
    };
  }
  const url = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
  return { kind: "image", name: file.name, mediaType: file.type, url };
}
