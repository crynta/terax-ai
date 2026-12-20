import "./markdownPreview.css";
import type { WorkspaceEnv } from "@/core/commands";
import { createAssetGrant } from "@/core/assetGrant";
import { previewBoundary } from "@/features/markdown/lib/assetPath";
import { findMarkdownFragment } from "@/features/markdown/lib/headingAnchors";
import { createEffect, createMemo, createSignal, Show } from "solid-js";
import { type MarkdownView, MarkdownViewToggle } from "@/ui/MarkdownViewToggle";
import { parseMarkdown } from "./markdownContent";
import {
  createMarkdownDocument,
  type MarkdownStatus,
} from "./markdownDocument";
import { renderMarkdown } from "./renderMarkdown";

export type MarkdownPreviewProps = {
  path: string;
  workspace?: WorkspaceEnv | null;
  workspaceRoot?: string | null;
  visible: boolean;
  onSetView: (mode: MarkdownView) => void;
  onOpenFile?: (path: string, pin?: boolean, fragment?: string) => void;
  scrollToFragment?: string | null;
  onFragmentConsumed?: () => void;
  onRunCommand?: (command: string) => boolean;
};

function documentMessage(status: MarkdownStatus) {
  switch (status.kind) {
    case "loading":
      return "Loading…";
    case "error":
      return `Failed to read file: ${status.message}`;
    case "binary":
      return "Binary file — cannot render as markdown.";
    case "toolarge":
      return `File is ${status.size} bytes; limit ${status.limit}.`;
    case "ready":
      return null;
  }
}

export function MarkdownPreviewPane(props: MarkdownPreviewProps) {
  const workspace = () => props.workspace ?? null;
  const status = createMarkdownDocument(
    () => props.path,
    () => props.visible,
    workspace,
  );
  const content = createMemo(() => {
    const current = status();
    return current.kind === "ready" ? current.content : null;
  });
  const tree = createMemo(() => {
    const text = content();
    return text === null ? null : parseMarkdown(text);
  });
  const boundary = createMemo(() =>
    previewBoundary(props.path, props.workspaceRoot ?? null),
  );
  const grant = createAssetGrant(
    () => (content() === null ? null : boundary()),
    workspace,
  );
  let scroll!: HTMLDivElement;
  let body!: HTMLDivElement;
  let scrollTop = 0;
  const [localImages, setLocalImages] = createSignal<
    ReturnType<typeof renderMarkdown>["localImages"]
  >([]);

  const renderInput = createMemo(() => ({
    tree: tree(),
    path: props.path,
    boundary: boundary(),
  }));

  createEffect(
    () => props.path,
    () => {
      scrollTop = 0;
      scroll.scrollTop = 0;
    },
  );

  createEffect(renderInput, (input) => {
    if (!input.tree) {
      body.replaceChildren();
      setLocalImages([]);
      return;
    }

    const controller = new AbortController();
    const rendered = renderMarkdown(input.tree, {
      path: input.path,
      boundary: input.boundary,
      openFile: (...args) => props.onOpenFile?.(...args),
      runCommand: (command) => props.onRunCommand?.(command) ?? false,
      signal: controller.signal,
    });
    body.replaceChildren(rendered.fragment);
    setLocalImages(rendered.localImages);
    if (scroll.scrollTop !== scrollTop) scroll.scrollTop = scrollTop;
    return () => controller.abort();
  });

  createEffect(
    () =>
      localImages().map(({ image, path }) => ({
        image,
        src: grant.urlFor(path),
      })),
    (images) => {
      for (const { image, src } of images) {
        if (src && image.getAttribute("src") !== src) image.src = src;
        if (!src && image.hasAttribute("src")) image.removeAttribute("src");
      }
    },
  );

  createEffect(
    () => ({
      visible: props.visible,
      fragment: props.scrollToFragment,
      input: renderInput(),
    }),
    ({ visible, fragment, input }) => {
      if (!visible || !fragment || !input.tree) return;
      findMarkdownFragment(body, fragment)?.scrollIntoView({ block: "start" });
      props.onFragmentConsumed?.();
    },
  );

  createEffect(
    () => props.visible,
    (visible) => {
      if (visible) return;
      for (const menu of body.querySelectorAll<HTMLButtonElement>(
        'button[aria-expanded="true"]',
      )) {
        menu.click();
      }
      body.querySelector<HTMLDialogElement>("dialog[open]")?.close();
    },
  );

  return (
    <div
      class={[
        "relative flex h-full w-full flex-col overflow-hidden bg-background",
        !props.visible && "pointer-events-none",
      ]}
    >
      <MarkdownViewToggle
        mode="rendered"
        onChange={(mode) => props.onSetView(mode)}
      />
      <div
        ref={scroll}
        onScroll={() => {
          scrollTop = scroll.scrollTop;
        }}
        class="flex-1 overflow-auto"
      >
        <div class="px-8 py-6">
          <Show when={documentMessage(status())}>
            {(message) => (
              <p
                class={[
                  "text-[12px]",
                  status().kind === "error"
                    ? "text-destructive"
                    : "text-muted-foreground",
                ]}
              >
                {message()}
              </p>
            )}
          </Show>
          <Show when={grant.error()}>
            {(error) => (
              <div class="mb-3 text-xs text-muted-foreground">
                <p role="alert">Local images unavailable: {error()}</p>
                <button type="button" class="underline" onClick={grant.retry}>
                  Retry images
                </button>
              </div>
            )}
          </Show>
          <div
            ref={body}
            class="select-text space-y-4 whitespace-normal [&>*:first-child]:mt-0 [&>*:last-child]:mb-0"
          />
        </div>
      </div>
    </div>
  );
}
