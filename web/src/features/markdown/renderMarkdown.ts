import { openExternalUrl } from "@/core/external-link";
import { writeClipboardText } from "@/core/textClipboard";
import { cn } from "@/core/utils";
import type { HastNode } from "@/features/markdown/lib/assetPath";
import { buttonVariants } from "@/ui/button";
import { toast } from "@/ui/toast";
import {
  ArrowRight01Icon,
  CheckmarkCircle01Icon,
  CopyIcon,
  TerminalIcon,
} from "@hugeicons/core-free-icons";
import { classifyImage, classifyLink } from "./markdownContent";
import { downloadImage } from "./markdownDownloads";
import { codeIcon, previewIcon } from "./markdownIcons";
import { wrapMarkdownTable } from "./markdownTable";

type Link = NonNullable<ReturnType<typeof classifyLink>>;
type RenderOptions = {
  path: string;
  boundary: string;
  openFile?: (path: string, pin?: boolean, fragment?: string) => void;
  runCommand?: (command: string) => boolean;
  signal: AbortSignal;
};

const styles: Record<string, string> = {
  blockquote:
    "my-4 border-muted-foreground/30 border-l-4 pl-4 text-muted-foreground italic",
  code: "rounded bg-muted/70 px-1.5 py-0.5 font-mono text-[0.875em] text-foreground",
  h1: "mt-6 mb-2 font-semibold text-3xl",
  h2: "mt-6 mb-2 font-semibold text-2xl",
  h3: "mt-6 mb-2 font-semibold text-xl",
  h4: "mt-6 mb-2 font-semibold text-lg",
  h5: "mt-6 mb-2 font-semibold text-base",
  h6: "mt-6 mb-2 font-semibold text-sm",
  hr: "my-6 border-border",
  li: "py-1 [&>p]:inline",
  ol: "list-inside list-decimal whitespace-normal [li_&]:pl-6",
  pre: "overflow-x-auto",
  strong: "font-semibold",
  sub: "text-sm",
  sup: "text-sm",
  table: "w-full divide-y divide-border",
  tbody: "divide-y divide-border",
  td: "px-4 py-2 text-sm",
  th: "whitespace-nowrap px-4 py-2 text-left font-semibold text-sm",
  thead: "bg-muted/80",
  tr: "border-border",
  ul: "list-inside list-disc whitespace-normal [li_&]:pl-6",
};

const attributes: Record<string, string> = {
  ariaDescribedBy: "aria-describedby",
  ariaLabel: "aria-label",
  ariaLabelledBy: "aria-labelledby",
  colSpan: "colspan",
  dataFootnoteBackref: "data-footnote-backref",
  dataFootnoteRef: "data-footnote-ref",
  dataFootnotes: "data-footnotes",
  dataMarkdownHeading: "data-markdown-heading",
  dir: "dir",
  height: "height",
  id: "id",
  lang: "lang",
  open: "open",
  rowSpan: "rowspan",
  start: "start",
  title: "title",
  width: "width",
};

const posixShell = new Set([
  "bash",
  "sh",
  "zsh",
  "shell",
  "console",
  "shellscript",
]);
const psShell = new Set(["powershell", "pwsh", "ps1", "ps"]);
const cmdShell = new Set(["cmd", "bat", "batch"]);

function element<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
) {
  const result = document.createElement(tag);
  if (className) result.className = className;
  if (text !== undefined) result.textContent = text;
  return result;
}

function feedback(button: HTMLButtonElement, signal: AbortSignal) {
  const original = Array.from(button.childNodes);
  let timer: number | undefined;
  function clear() {
    window.clearTimeout(timer);
    button.replaceChildren(...original);
    signal.removeEventListener("abort", clear);
  }
  return (...content: (string | Node)[]) => {
    if (signal.aborted) return;
    clear();
    button.replaceChildren(...content);
    timer = window.setTimeout(clear, 1500);
    signal.addEventListener("abort", clear, { once: true });
  };
}

function nodeText(node: HastNode): string {
  if (node.type === "text") return node.value ?? "";
  return node.children?.map(nodeText).join("") ?? "";
}

function codeBlock(code: HastNode, language: string, options: RenderOptions) {
  const text = nodeText(code).replace(/\n$/, "");
  const lower = language.toLowerCase();
  const prompt = posixShell.has(lower)
    ? "$"
    : psShell.has(lower)
      ? "PS>"
      : cmdShell.has(lower)
        ? ">"
        : null;
  const label = posixShell.has(lower)
    ? "bash"
    : lower === "pwsh" || lower === "ps1"
      ? "powershell"
      : lower === "bat" || lower === "batch"
        ? "cmd"
        : lower;
  const card = element(
    "div",
    prompt
      ? "not-prose my-2 overflow-hidden rounded-lg border border-border/50 bg-muted/40"
      : "not-prose my-2 overflow-hidden rounded-lg border border-border/50 bg-muted/30",
  );
  const header = element(
    "div",
    prompt
      ? "flex items-center justify-between gap-2 px-3 py-1.5"
      : "flex items-center justify-between gap-2 border-b border-border/40 bg-muted/20 px-3 py-1",
  );
  header.append(
    element(
      "span",
      "font-mono text-[10px] uppercase tracking-wide text-muted-foreground",
      label,
    ),
  );
  const actions = element("div", "flex items-center gap-1");
  const copy = element(
    "button",
    cn(
      buttonVariants({
        size: "icon",
        variant: "ghost",
        class: "size-5 shrink-0 text-muted-foreground hover:text-foreground",
      }),
    ),
  );
  copy.type = "button";
  copy.setAttribute("aria-label", "Copy code");
  copy.append(codeIcon(CopyIcon, 16));
  const copied = feedback(copy, options.signal);
  copy.addEventListener("click", () => {
    void writeClipboardText(text)
      .then(() => copied(codeIcon(CheckmarkCircle01Icon, 16)))
      .catch(() => {});
  });

  if (prompt) {
    const run = element(
      "button",
      cn(
        buttonVariants({
          size: "sm",
          variant: "ghost",
          class:
            "h-5 gap-1 px-1.5 text-[10px] font-medium text-muted-foreground hover:text-foreground",
        }),
      ),
    );
    run.type = "button";
    run.title = "Run in active terminal";
    run.setAttribute("aria-label", run.title);
    run.append(codeIcon(ArrowRight01Icon, 11, 1.75), "Run");
    const sent = feedback(run, options.signal);
    run.addEventListener("click", () => {
      if (options.runCommand?.(text))
        sent(codeIcon(TerminalIcon, 11, 1.75), "Sent");
    });
    actions.append(run);
  }
  actions.append(copy);
  header.append(actions);
  const pre = element(
    "pre",
    prompt
      ? "m-0 overflow-x-auto px-3 py-2 font-mono text-[12px] leading-relaxed text-foreground"
      : "m-0 px-3 py-2.5 font-mono text-[11.5px] leading-relaxed text-foreground",
  );
  if (prompt) {
    pre.classList.add(
      text.includes("\n") ? "whitespace-pre" : "whitespace-pre-wrap",
    );
    for (const line of text.split("\n")) {
      const row = element("span", "flex");
      const prefix = element(
        "span",
        "mr-2 select-none text-muted-foreground/70",
        prompt,
      );
      prefix.setAttribute("aria-hidden", "true");
      row.append(prefix, element("span", undefined, line));
      pre.append(row);
    }
  } else {
    pre.textContent = text;
    void import("@/core/codeHighlight")
      .then(({ highlight }) =>
        options.signal.aborted ? null : highlight(text, lower),
      )
      .then((nodes) => {
        if (!nodes || options.signal.aborted) return;
        const highlighted = document.createDocumentFragment();
        for (const node of nodes) {
          highlighted.append(
            node.kind === "break"
              ? document.createTextNode("\n")
              : element("span", node.cls, node.value),
          );
        }
        pre.replaceChildren(highlighted);
      })
      .catch(() => {});
  }
  const body = element(
    "div",
    prompt ? "border-t border-border/40 bg-background/40" : "overflow-x-auto",
  );
  body.append(pre);
  card.append(header, body);
  return card;
}

function configureLink(
  anchor: HTMLAnchorElement,
  link: Link,
  options: RenderOptions,
) {
  anchor.setAttribute("href", link.href);
  anchor.rel = "noreferrer";
  const activate = (event: MouseEvent) => {
    if (event.defaultPrevented) return;
    event.preventDefault();
    if (options.signal.aborted) return;
    // Middle-click may open external links, but must never navigate the webview.
    if (event.type === "auxclick") {
      if (event.button !== 1 || link.kind !== "external") return;
    } else if (event.button !== 0) return;
    event.stopPropagation();
    if (link.kind === "local") {
      options.openFile?.(link.path, true, link.fragment);
      return;
    }
    void openExternalUrl(link.href, (opened) => {
      if (!opened && !options.signal.aborted) {
        toast.error("Could not open link", {
          id: "markdown-open-link",
          description: "Copy the link address or check your default app.",
        });
      }
    });
  };
  anchor.addEventListener("click", activate);
  anchor.addEventListener("auxclick", activate);
}

export function renderMarkdown(tree: HastNode, options: RenderOptions) {
  const localImages: Array<{ image: HTMLImageElement; path: string }> = [];
  function visit(node: HastNode, insideLink = false): Node {
    if (node.type === "text") return document.createTextNode(node.value ?? "");
    if (!node.tagName) return document.createDocumentFragment();
    const tag = node.tagName;
    const props = node.properties ?? {};

    if (tag === "img") {
      const image = classifyImage(
        options.path,
        options.boundary,
        String(props.src ?? ""),
      );
      const alt = String(props.alt ?? "");
      if (image?.kind === "remote") {
        if (insideLink)
          return element("span", undefined, alt || "Remote image");
        const link = element(
          "a",
          undefined,
          alt ? `Open image in browser: ${alt}` : "Open image in browser",
        );
        configureLink(link, { kind: "external", href: image.url }, options);
        return link;
      }

      const holder = element(
        "span",
        "markdown-image group relative my-4 inline-block",
      );
      const unavailable = element(
        "span",
        "text-muted-foreground text-xs italic",
        "Image not available",
      );
      if (alt) unavailable.title = alt;
      if (!image) {
        holder.append(unavailable);
        return holder;
      }

      const img = element("img", "max-w-full rounded-lg");
      img.alt = alt;
      if (typeof props.title === "string") img.title = props.title;
      for (const dimension of ["width", "height"] as const) {
        const value = props[dimension];
        if (typeof value === "number")
          img.setAttribute(dimension, String(value));
      }
      const download = element("button", "markdown-image-download");
      download.type = "button";
      download.append(previewIcon("download"));
      download.title = "Download image";
      download.setAttribute("aria-label", download.title);
      download.hidden = true;
      const path = image.kind === "local" ? image.path : undefined;
      download.addEventListener("auxclick", (event) => {
        event.preventDefault();
        event.stopPropagation();
      });
      download.addEventListener("click", (event) => {
        event.preventDefault();
        event.stopPropagation();
        void downloadImage(img, options.signal, path);
      });
      img.addEventListener("error", () => {
        img.hidden = true;
        unavailable.hidden = false;
        download.hidden = true;
      });
      img.addEventListener("load", () => {
        img.hidden = false;
        unavailable.hidden = true;
        download.hidden = false;
      });
      unavailable.hidden = true;
      if (image.kind === "local") {
        localImages.push({ image: img, path: image.path });
      } else {
        img.src = image.url;
      }
      const overlay = element("span", "markdown-image-overlay");
      overlay.setAttribute("aria-hidden", "true");
      holder.append(img, unavailable, overlay, download);
      return holder;
    }

    if (tag === "pre") {
      const code = node.children?.find((child) => child.tagName === "code");
      const lang = String(code?.properties?.className ?? "").match(
        /language-([^\s,]+)/,
      )?.[1];
      if (code && lang) return codeBlock(code, lang, options);
    }

    const result = document.createElement(tag);
    if (Object.hasOwn(styles, tag)) result.className = styles[tag];
    if (
      tag === "li" &&
      Array.isArray(props.className) &&
      props.className.includes("task-list-item")
    ) {
      result.classList.add("list-none");
    }
    for (const [property, attribute] of Object.entries(attributes)) {
      const value = props[property];
      if (value === true) result.setAttribute(attribute, "");
      else if (typeof value === "string" || typeof value === "number")
        result.setAttribute(attribute, String(value));
      else if (Array.isArray(value))
        result.setAttribute(attribute, value.join(" "));
    }
    if (
      props.align === "left" ||
      props.align === "right" ||
      props.align === "center"
    ) {
      result.style.textAlign = props.align;
    }
    if (result instanceof HTMLInputElement) {
      result.type = "checkbox";
      result.disabled = true;
      result.checked = props.checked === true;
    }
    if (result instanceof HTMLAnchorElement) {
      const link = classifyLink(options.path, String(props.href ?? ""));
      if (link) configureLink(result, link, options);
    }

    for (const child of node.children ?? []) {
      result.append(visit(child, insideLink || tag === "a"));
    }
    if (result instanceof HTMLTableElement)
      return wrapMarkdownTable(result, options.signal);
    return result;
  }

  const fragment = document.createDocumentFragment();
  for (const child of tree.children ?? []) fragment.append(visit(child));
  return { fragment, localImages };
}
