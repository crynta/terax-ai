import { writeClipboardText } from "@/core/textClipboard";
import { downloadBlob } from "./markdownDownloads";
import { previewIcon } from "./markdownIcons";

type Format = "Markdown" | "CSV" | "TSV";
const formats: Format[] = ["Markdown", "CSV", "TSV"];

function serialize(table: HTMLTableElement, format: Format) {
  const rows = Array.from(table.rows, (row) =>
    Array.from(row.cells, (cell) => cell.textContent?.trim() ?? ""),
  );
  if (format === "CSV") {
    return rows
      .map((row) =>
        row
          .map((cell) =>
            /[",\r\n]/.test(cell) ? `"${cell.replace(/"/g, '""')}"` : cell,
          )
          .join(","),
      )
      .join("\n");
  }
  if (format === "TSV") {
    return rows
      .map((row) =>
        row.map((cell) => cell.replace(/[\t\r\n]+/g, " ")).join("\t"),
      )
      .join("\n");
  }
  const header = rows[0];
  if (!header) return "";
  rows.splice(
    1,
    0,
    header.map(() => "---"),
  );
  return rows
    .map(
      (row) =>
        `| ${row.map((cell) => cell.replace(/\|/g, "\\|").replace(/\n/g, " ")).join(" | ")} |`,
    )
    .join("\n");
}

function exportTable(table: HTMLTableElement) {
  const copy = table.cloneNode(true) as HTMLTableElement;
  for (const image of copy.querySelectorAll("img")) {
    image.removeAttribute("src");
  }
  for (const control of copy.querySelectorAll(
    "[hidden], .markdown-image-download",
  )) {
    control.remove();
  }
  return copy;
}

function action(label: string, content: string | SVGSVGElement) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "markdown-table-action";
  button.title = label;
  button.setAttribute("aria-label", label);
  button.append(content);
  return button;
}

function formatMenu(
  label: string,
  icon: "copy" | "download",
  formats: readonly Format[],
  select: (format: Format) => Promise<void> | void,
  signal: AbortSignal,
) {
  const wrapper = document.createElement("div");
  wrapper.className = "markdown-table-menu";
  const trigger = action(label, previewIcon(icon));
  const menu = document.createElement("div");
  menu.className = "markdown-table-formats";
  function dismissOutside(event: PointerEvent) {
    if (!event.composedPath().includes(wrapper)) setOpen(false);
  }
  function dismissOnEscape(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    setOpen(false);
    trigger.focus();
    event.preventDefault();
    event.stopPropagation();
  }
  function setOpen(open: boolean) {
    trigger.setAttribute("aria-expanded", String(open));
    menu.hidden = !open;
    if (open) {
      document.addEventListener("pointerdown", dismissOutside, { signal });
      document.addEventListener("keydown", dismissOnEscape, {
        capture: true,
        signal,
      });
    } else {
      document.removeEventListener("pointerdown", dismissOutside);
      document.removeEventListener("keydown", dismissOnEscape, true);
    }
  }
  setOpen(false);
  trigger.addEventListener("click", () => setOpen(menu.hidden === true));
  for (const format of formats) {
    const option = action(`${label} as ${format}`, format);
    option.addEventListener("click", async () => {
      try {
        await select(format);
        setOpen(false);
        if (!signal.aborted) trigger.focus();
      } catch {
        // Clipboard and downloads depend on the webview's available APIs.
      }
    });
    menu.append(option);
  }
  wrapper.append(trigger, menu);
  return wrapper;
}

export function wrapMarkdownTable(
  table: HTMLTableElement,
  signal: AbortSignal,
) {
  const wrapper = document.createElement("div");
  wrapper.className =
    "my-4 flex flex-col gap-2 rounded-lg border border-border bg-sidebar p-2";
  const viewport = document.createElement("div");
  viewport.className = "markdown-table-viewport";
  viewport.append(table);

  const controls = document.createElement("div");
  controls.className = "flex items-center justify-end gap-1";
  const copy = formatMenu(
    "Copy table",
    "copy",
    formats,
    (format) => {
      const exported = exportTable(table);
      const value = serialize(exported, format);
      const clipboard = navigator.clipboard;
      if (
        typeof clipboard?.write === "function" &&
        typeof ClipboardItem === "function"
      ) {
        const item = new ClipboardItem({
          "text/plain": new Blob([value], { type: "text/plain" }),
          "text/html": new Blob([exported.outerHTML], { type: "text/html" }),
        });
        return writeClipboardText(value, {
          write: () => clipboard.write([item]),
        });
      }
      return writeClipboardText(value);
    },
    signal,
  );
  const download = formatMenu(
    "Download table",
    "download",
    ["CSV", "Markdown"],
    (format) => {
      const csv = format === "CSV";
      downloadBlob(
        new Blob([serialize(exportTable(table), format)], {
          type: csv ? "text/csv" : "text/markdown",
        }),
        csv ? "table.csv" : "table.md",
      );
    },
    signal,
  );
  const fullscreen = action("View table fullscreen", previewIcon("fullscreen"));
  const dialog = document.createElement("dialog");
  dialog.className = "markdown-table-fullscreen";
  dialog.setAttribute("aria-label", "Markdown table");
  const close = action("Exit fullscreen", previewIcon("close"));
  const dialogBar = document.createElement("div");
  dialogBar.className = "flex items-center justify-end gap-1";
  dialogBar.append(close);
  dialog.append(dialogBar);
  fullscreen.addEventListener("click", () => {
    dialogBar.prepend(copy, download);
    dialog.append(viewport);
    dialog.showModal();
  });
  close.addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => {
    controls.prepend(copy, download);
    wrapper.insertBefore(viewport, dialog);
    if (!signal.aborted) fullscreen.focus();
  });
  signal.addEventListener(
    "abort",
    () => {
      if (dialog.open) dialog.close();
    },
    { once: true },
  );

  controls.append(copy, download, fullscreen);
  wrapper.append(controls, viewport, dialog);
  return wrapper;
}
