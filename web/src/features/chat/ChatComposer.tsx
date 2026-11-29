import type { Attachment, WorkspaceEnv } from "@/core/commands";
import { ChromePopover } from "@/features/header/ChromePopover";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import {
  Add01Icon,
  ArrowUp01Icon,
  Cancel01Icon,
} from "@hugeicons/core-free-icons";
import { checkReadable } from "@shared/modules/ai/lib/security";
import type { JSX } from "@solidjs/web";
import { createSignal, For, Loading, lazy, onCleanup, Show } from "solid-js";
import { composerTrigger, createComposerPicker } from "./composerPicker";

const VoiceInput = lazy(() => import("./VoiceInput"));

export interface Draft {
  text: string;
  paths: string[];
  attachments: Attachment[];
}

const MAX_IMAGE_BYTES = 8 * 1024 * 1024;
const MAX_DATA_URL_BYTES = Math.ceil((MAX_IMAGE_BYTES * 4) / 3) + 128;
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
  models: { id: string; name: string }[];
  activeFile?: string | null;
  planMode: boolean;
  pendingEdits: number;
  onDraft: (draft: Draft) => void;
  onModel: (modelId: string) => void;
  onPlanMode: (enabled: boolean) => void;
  onReview: () => void;
  onSettings: () => void;
  onSubmit: () => void;
  onCancel: () => void;
  onError: (error: unknown) => void;
}) {
  let fileInput!: HTMLInputElement;
  let textarea!: HTMLTextAreaElement;
  const picker = createComposerPicker(
    () => props.workspaceRoot,
    () => props.workspace,
  );
  const updatePicker = () =>
    picker.setTrigger(composerTrigger(textarea.value, textarea.selectionStart));
  function pick(index: number) {
    const match = picker.trigger();
    const item = picker.choices()[index];
    if (!match || !item) return;
    const draft = props.draft;
    const replacement = item.path ? "" : `${item.token} `;
    props.onDraft({
      ...draft,
      text:
        draft.text.slice(0, match.start) +
        replacement +
        draft.text.slice(match.end),
      paths:
        item.path && !draft.paths.includes(item.path)
          ? [...draft.paths, item.path]
          : draft.paths,
    });
    picker.setTrigger(undefined);
    const caret = match.start + replacement.length;
    requestAnimationFrame(() => {
      if (!disposed) {
        textarea.focus();
        textarea.setSelectionRange(caret, caret);
      }
    });
  }
  const [attachmentBusy, setAttachmentBusy] = createSignal(false);
  const [path, setPath] = createSignal("");
  let disposed = false;
  onCleanup(() => {
    disposed = true;
  });
  const submit = (event: Event) => {
    event.preventDefault();
    if (!canSubmit()) return;
    picker.setTrigger(undefined);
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
  const addPath = (path: string) => {
    const value = path.trim();
    if (value && !props.draft.paths.includes(value)) {
      props.onDraft({ ...props.draft, paths: [...props.draft.paths, value] });
    }
  };
  const collectFiles = async (files: FileList | File[]) => {
    if (attachmentBusy()) return;
    const existing = props.draft.attachments.reduce(
      (total, item) =>
        total + (item.kind === "image" ? item.url.length : item.text.length),
      0,
    );
    const selected = Array.from(files);
    const projected = selected.reduce(
      (total, file) => total + Math.ceil((file.size * 4) / 3) + 128,
      existing,
    );
    if (projected > MAX_DATA_URL_BYTES) {
      props.onError(new Error("Attachments exceed the size limit."));
      return;
    }
    setAttachmentBusy(true);
    try {
      const results = await Promise.allSettled(selected.map(readImage));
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
    const images = Array.from(event.clipboardData?.files ?? []).filter((file) =>
      IMAGE_MIME.test(file.type),
    );
    if (!images.length || props.busy || attachmentBusy()) return;
    event.preventDefault();
    void collectFiles(images);
  };
  return (
    <form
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
      <Show when={picker.trigger() && picker.choices().length}>
        <div
          role="listbox"
          aria-label="Prompt suggestions"
          class="absolute bottom-full left-0 z-20 mb-1 max-h-60 min-w-56 overflow-auto rounded-lg border border-border bg-popover p-1 shadow-lg"
        >
          <For each={picker.choices()}>
            {(item, i) => (
              <button
                type="button"
                role="option"
                aria-selected={i() === picker.index() ? "true" : "false"}
                class={`block w-full truncate rounded px-2 py-1 text-left text-xs ${i() === picker.index() ? "bg-accent" : ""}`}
                onPointerDown={(e) => e.preventDefault()}
                onPointerMove={() => picker.setIndex(i())}
                onClick={() => pick(i())}
              >
                {item.path ? item.label : `${item.token} · ${item.label}`}
              </button>
            )}
          </For>
        </div>
      </Show>
      <textarea
        ref={textarea}
        onClick={updatePicker}
        onBlur={() => picker.setTrigger(undefined)}
        aria-label="Message"
        placeholder="Ask Terax anything   -   # for snippets and commands, @ for files"
        rows={1}
        value={props.draft.text}
        onInput={(event) => {
          props.onDraft({ ...props.draft, text: event.currentTarget.value });
          updatePicker();
        }}
        onPaste={paste}
        onKeyDown={(event) => {
          if (event.isComposing) return;
          const count = picker.choices().length;
          if (picker.trigger() && count) {
            if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              event.preventDefault();
              picker.setIndex(
                (i) =>
                  (i + (event.key === "ArrowDown" ? 1 : count - 1)) % count,
              );
              return;
            }
            if (event.key === "Escape") {
              event.preventDefault();
              picker.setTrigger(undefined);
              return;
            }
            if (
              event.key === "Tab" ||
              (event.key === "Enter" && !event.shiftKey)
            ) {
              event.preventDefault();
              pick(picker.index());
              return;
            }
          }
          if (event.key === "Enter" && !event.shiftKey) {
            submit(event);
          }
        }}
        class="max-h-40 w-full resize-none bg-transparent px-1 text-[13px] leading-relaxed outline-none placeholder:text-muted-foreground/60"
      />
      <div class="flex items-center gap-1">
        <ChromePopover
          label="Attach context"
          side="top"
          class="w-64 space-y-1.5 p-2"
          trigger={({ id, open, toggle }) => (
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              title="Attach context"
              aria-label="Attach context"
              aria-haspopup="dialog"
              aria-expanded={open() ? "true" : "false"}
              aria-controls={id}
              disabled={props.busy || attachmentBusy()}
              onClick={toggle}
            >
              <Icon icon={Add01Icon} size={13} strokeWidth={1.75} />
            </Button>
          )}
        >
          {(close) => (
            <>
              <Button
                type="button"
                size="xs"
                variant="ghost"
                onClick={() => {
                  close();
                  fileInput.click();
                }}
              >
                Choose images…
              </Button>
              <Show when={props.activeFile}>
                {(file) => (
                  <Button
                    type="button"
                    size="xs"
                    variant="ghost"
                    onClick={() => {
                      addPath(file());
                      close();
                    }}
                  >
                    Attach active file
                  </Button>
                )}
              </Show>
              <div class="flex gap-1">
                <input
                  value={path()}
                  onInput={(event) => setPath(event.currentTarget.value)}
                  aria-label="Workspace file path"
                  placeholder="Workspace file path"
                  class="min-w-0 flex-1 rounded border border-border bg-background px-1 text-xs"
                  onKeyDown={(event) => {
                    if (event.key !== "Enter") return;
                    event.preventDefault();
                    addPath(path());
                    setPath("");
                    close();
                  }}
                />
                <Button
                  type="button"
                  size="xs"
                  onClick={() => {
                    addPath(path());
                    setPath("");
                    close();
                  }}
                >
                  Attach
                </Button>
              </div>
            </>
          )}
        </ChromePopover>
        <input
          type="file"
          accept="image/png,image/jpeg,image/gif,image/webp,image/bmp,image/avif"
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
        <select
          aria-label="Model"
          title="Model"
          class="ml-auto min-w-0 max-w-36 truncate rounded-md border-none bg-transparent px-1 text-[11px] text-muted-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
          value={props.modelId}
          onChange={(event) => props.onModel(event.currentTarget.value)}
        >
          <Show
            when={!props.models.some((model) => model.id === props.modelId)}
          >
            <option value={props.modelId}>
              {props.modelId || "Default model"}
            </option>
          </Show>
          <For each={props.models} keyed={(model) => model.id}>
            {(model) => <option value={model().id}>{model().name}</option>}
          </For>
        </select>
        <Button
          type="button"
          size="xs"
          variant="ghost"
          onClick={props.onSettings}
        >
          Configure models
        </Button>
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
    </form>
  );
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

async function readImage(file: File): Promise<Attachment> {
  const allowed = checkReadable(file.webkitRelativePath || file.name);
  if (!allowed.ok) throw new Error(allowed.reason);
  if (!IMAGE_MIME.test(file.type))
    throw new Error(`Use a workspace path to attach ${file.name}.`);
  const url = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
  return { kind: "image", name: file.name, mediaType: file.type, url };
}
