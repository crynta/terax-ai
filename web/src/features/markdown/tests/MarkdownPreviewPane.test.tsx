import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { type Accessor, createMemo, createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { MarkdownPreviewPane } from "../MarkdownPreviewPane";
import type { MarkdownStatus } from "../markdownDocument";

const mock = vi.hoisted(() => ({
  status: vi.fn(),
  urlFor: vi.fn(),
  error: vi.fn(),
  retry: vi.fn(),
  openUrl: vi.fn().mockResolvedValue(undefined),
  notify: vi.fn(),
}));
vi.mock("../markdownDocument", () => ({ createMarkdownDocument: mock.status }));
vi.mock("@/core/assetGrant", () => ({
  createAssetGrant: () => ({
    urlFor: mock.urlFor,
    error: mock.error,
    retry: mock.retry,
  }),
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: mock.openUrl }));
vi.mock("@/ui/toast", () => ({ toast: { error: mock.notify } }));

function showDocument(content: string) {
  const [status, setStatus] = createSignal<MarkdownStatus>({
    kind: "ready",
    content,
  });
  mock.status.mockReturnValue(status satisfies Accessor<MarkdownStatus>);
  return setStatus;
}

beforeEach(() => {
  vi.clearAllMocks();
  mock.error.mockReturnValue(null);
  mock.urlFor.mockImplementation(
    (path: string) =>
      `asset://localhost/${encodeURIComponent(path)}?token=grant`,
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("routes external links through the native opener exactly once without webview navigation", () => {
  showDocument("[**site**](https://example.com/guide) and [local](./notes.md)");
  const openFile = vi.fn();
  const view = render(() => (
    <MarkdownPreviewPane
      path="/w/readme.md"
      workspaceRoot="/w"
      visible
      onOpenFile={openFile}
      onSetView={vi.fn()}
    />
  ));
  const site = view.getByRole("link", { name: "site" });
  const local = view.getByRole("link", { name: "local" });
  expect(site.hasAttribute("target")).toBe(false);
  expect(local.hasAttribute("target")).toBe(false);
  const bubble = vi.fn();
  view.container.addEventListener("click", bubble);
  view.container.addEventListener("auxclick", bubble);
  const click = (element: Element, button: number) => {
    const event = new MouseEvent(button ? "auxclick" : "click", {
      button,
      bubbles: true,
      cancelable: true,
    });
    element.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
  };
  click(view.getByText("site"), 0);
  click(site, 1);
  click(local, 0);
  expect(bubble).not.toHaveBeenCalled();
  click(local, 1);
  click(site, 2);
  fireEvent.click(site, { button: 1 });
  fireEvent.click(site, { button: 2 });
  site.addEventListener("click", (event) => event.preventDefault(), true);
  click(site, 0);
  expect(mock.openUrl.mock.calls).toEqual([
    ["https://example.com/guide"],
    ["https://example.com/guide"],
  ]);
  expect(openFile.mock.calls).toEqual([["/w/notes.md", true, undefined]]);
});

it.each(["current", "closed"] as const)(
  "reports an unavailable link handler only for the current preview (%s)",
  async (state) => {
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      showDocument("Open https://example.com/guide.");
      const view = render(() => (
        <MarkdownPreviewPane
          path="/w/readme.md"
          workspaceRoot="/w"
          visible
          onSetView={vi.fn()}
        />
      ));
      const link = view.getByRole("link", {
        name: "https://example.com/guide",
      });
      mock.openUrl.mockRejectedValueOnce(new Error("No default browser"));
      fireEvent.click(link);
      if (state === "closed") view.unmount();
      await waitFor(() => expect(log).toHaveBeenCalledOnce());
      if (state === "closed") {
        expect(mock.notify).not.toHaveBeenCalled();
        fireEvent.click(link);
        expect(mock.openUrl).toHaveBeenCalledTimes(1);
      } else {
        expect(mock.notify).toHaveBeenCalledExactlyOnceWith(
          "Could not open link",
          expect.objectContaining({
            description: expect.stringMatching(/default app/i),
          }),
        );
        fireEvent.click(link);
        expect(mock.openUrl).toHaveBeenCalledTimes(2);
      }
    } finally {
      log.mockRestore();
    }
  },
);

it("renders GFM, sanitized HTML and lazily highlighted fences", async () => {
  showDocument(
    [
      "# Overview",
      "- [x] Finished",
      "",
      "| Gear | Qty |",
      "| --- | ---: |",
      "| Cable | 2 |",
      "",
      "~~old~~ and `inline`[^source]",
      "",
      "```js",
      "const qty = 2;",
      "```",
      "",
      "<details><summary>More</summary>Extra</details>",
      "<script>window.sideEffect = true</script>",
      "",
      "[^source]: See docs@example.com for details.",
    ].join("\n"),
  );
  const view = render(() => (
    <MarkdownPreviewPane path="/w/readme.md" visible onSetView={vi.fn()} />
  ));
  expect(view.getByRole("heading", { name: "Overview" })).toBeTruthy();
  expect(view.getByRole<HTMLInputElement>("checkbox").checked).toBe(true);
  expect(view.getByRole<HTMLInputElement>("checkbox").disabled).toBe(true);
  expect(
    view.getByRole("checkbox").closest("li")?.classList.contains("list-none"),
  ).toBe(true);
  expect(view.getByRole("cell", { name: "Cable" })).toBeTruthy();
  expect(view.getByText("old").tagName).toBe("DEL");
  expect(view.getByText("inline").tagName).toBe("CODE");
  expect(view.container.querySelector("sup a")?.getAttribute("href")).toMatch(
    /^#.*fn-source$/,
  );
  expect(
    view.getByRole("link", { name: "docs@example.com" }).getAttribute("href"),
  ).toBe("mailto:docs@example.com");
  expect(view.getByText("More").tagName).toBe("SUMMARY");
  expect(view.container.querySelector("script")).toBeNull();
  await waitFor(() =>
    expect(view.container.querySelector(".tok-keyword")?.textContent).toBe(
      "const",
    ),
  );
});

it("routes scoped document links and explicit external links, and updates local grants in place", () => {
  showDocument(
    [
      "[next](Other%20guide.md#part-2) [local](#overview) [site](//example.com/guide)",
      "",
      "![Granted](./diagram.png)",
      "",
      "![Inline](data:image/png;base64,aGVsbG8=)",
      "",
      "![Remote](//example.com/figure.png)",
      "",
      "[![Wrapped](https://example.com/logo.png)](https://example.com)",
      "",
      "![Escape](../../outside.png) ![Secret](../.ssh/secret.png)",
      "",
      '<img src="/absolute.png" srcset="https://example.com/track.png 1x" onerror="bad()">',
      "",
      "[blocked](javascript:bad())",
    ].join("\n"),
  );
  const [token, setToken] = createSignal<string | null>("first");
  mock.urlFor.mockImplementation((path: string) => {
    const current = token();
    return current
      ? `asset://localhost/${encodeURIComponent(path)}?token=${current}`
      : null;
  });
  const openFile = vi.fn();
  const view = render(() => (
    <MarkdownPreviewPane
      path="/w/docs/readme.md"
      workspaceRoot="/w"
      visible
      onOpenFile={openFile}
      onSetView={vi.fn()}
    />
  ));
  fireEvent.click(view.getByRole("link", { name: "next" }));
  fireEvent.click(view.getByRole("link", { name: "local" }));
  fireEvent.click(view.getByRole("link", { name: "site" }));
  fireEvent.click(
    view.getByRole("link", { name: "Open image in browser: Remote" }),
  );
  expect(openFile.mock.calls).toEqual([
    ["/w/docs/Other guide.md", true, "part-2"],
    ["/w/docs/readme.md", true, "overview"],
  ]);
  expect(mock.openUrl.mock.calls).toEqual([
    ["https://example.com/guide"],
    ["https://example.com/figure.png"],
  ]);
  expect(view.getByRole("link", { name: "Wrapped" })).toBeTruthy();
  expect(view.getByText("blocked").hasAttribute("href")).toBe(false);
  expect(view.container.querySelectorAll("img")).toHaveLength(2);
  const local = view.getByAltText("Granted");
  expect(local.getAttribute("src")).toContain(
    "%2Fw%2Fdocs%2Fdiagram.png?token=first",
  );
  expect(view.getByAltText("Inline").getAttribute("src")).toBe(
    "data:image/png;base64,aGVsbG8=",
  );
  setToken(null);
  flush();
  expect(local.hasAttribute("src")).toBe(false);
  setToken("second");
  flush();
  expect(view.getByAltText("Granted")).toBe(local);
  expect(local.getAttribute("src")).toContain("?token=second");
});

it("delivers a duplicate-heading fragment only while visible and retains scroll through reload", () => {
  const setStatus = showDocument("## Install\n\n## Install\n\n## Install-1");
  const [visible, setVisible] = createSignal(false);
  const [fragment, setFragment] = createSignal<string | null>("install%2D1");
  const [path, setPath] = createSignal("/w/readme.md");
  const onSetView = vi.fn();
  const onFragmentConsumed = vi.fn(() => setFragment(null));
  const view = render(() => (
    <MarkdownPreviewPane
      path={path()}
      visible={visible()}
      scrollToFragment={fragment()}
      onFragmentConsumed={onFragmentConsumed}
      onSetView={onSetView}
    />
  ));
  const heading = view.getAllByRole("heading", { name: "Install" })[1];
  const jump = vi.fn();
  heading.scrollIntoView = jump;
  expect(onFragmentConsumed).not.toHaveBeenCalled();
  setVisible(true);
  flush();
  expect(jump).toHaveBeenCalledWith({ block: "start" });
  expect(onFragmentConsumed).toHaveBeenCalledOnce();
  expect(
    view.container.querySelector('[data-markdown-heading="install-1-1"]'),
  ).toBeTruthy();
  const scroll = view.container.querySelector<HTMLElement>(".overflow-auto");
  if (!scroll) throw new Error("Missing scroll region");
  scroll.scrollTop = 120;
  fireEvent.scroll(scroll);
  setStatus({ kind: "ready", content: "# Updated" });
  flush();
  expect(scroll.scrollTop).toBe(120);
  expect(view.getByRole("heading", { name: "Updated" })).toBeTruthy();
  setPath("/w/another.md");
  flush();
  expect(scroll.scrollTop).toBe(0);
  expect(
    view.getByRole("button", { name: "Rendered" }).getAttribute("aria-pressed"),
  ).toBe("true");
  expect(
    view.getByRole("button", { name: "Raw" }).getAttribute("aria-pressed"),
  ).toBe("false");
  fireEvent.click(view.getByRole("button", { name: "Raw" }));
  expect(onSetView).toHaveBeenCalledWith("raw");
});

it("copies table content without image URLs and closes fullscreen when hidden", async () => {
  showDocument(
    [
      "| Name | Illustration |",
      "| ---- | ------------ |",
      "| Cable | ![Local](./local.png) |",
      "| Plug | ![Inline](data:image/png;base64,aGVsbG8=) |",
    ].join("\n"),
  );
  const write = vi.fn().mockResolvedValue(undefined);
  const clipboard = { write };
  vi.stubGlobal("navigator", { clipboard });
  vi.stubGlobal(
    "ClipboardItem",
    class {
      constructor(readonly data: Record<string, Blob>) {}
    },
  );
  const [visible, setVisible] = createSignal(true);
  const view = render(() => (
    <MarkdownPreviewPane
      path="/w/readme.md"
      visible={visible()}
      onSetView={vi.fn()}
    />
  ));
  const copy = view.getByTitle("Copy table");
  fireEvent.click(copy);
  fireEvent.keyDown(document.body, { key: "Escape" });
  expect(copy.getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(copy);
  fireEvent.click(view.getByRole("button", { name: "Copy table as CSV" }));
  await waitFor(() => expect(write).toHaveBeenCalledOnce());
  const [{ data }] = write.mock.calls[0][0] as [{ data: Record<string, Blob> }];
  expect(await data["text/plain"].text()).toBe(
    "Name,Illustration\nCable,\nPlug,",
  );
  const html = await data["text/html"].text();
  expect(html).toContain('alt="Local"');
  expect(html).toContain('alt="Inline"');
  expect(html).not.toMatch(/(?:src=|token=|data:image)/);

  const dialog = view.container.querySelector("dialog");
  if (!dialog) throw new Error("Missing fullscreen dialog");
  // jsdom exposes the dialog element but does not implement the top layer.
  dialog.showModal = () => {
    dialog.open = true;
  };
  dialog.close = () => {
    dialog.open = false;
    dialog.dispatchEvent(new Event("close"));
  };
  fireEvent.click(view.getByRole("button", { name: "View table fullscreen" }));
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector("table")).toBeTruthy();
  setVisible(false);
  flush();
  expect(dialog.open).toBe(false);
  expect(view.getByRole("table")).toBeTruthy();
});

it("reads the document again when a person retries", () => {
  const read = vi.fn();
  mock.status.mockImplementation((path: Accessor<string>) => {
    const source = createMemo(() => {
      read(path());
      return {};
    });
    return () => {
      source();
      return { kind: "error", message: "Permission denied" };
    };
  });
  const view = render(() => (
    <MarkdownPreviewPane
      path="/w/readme.md"
      workspaceRoot="/w"
      visible
      onSetView={vi.fn()}
    />
  ));
  expect(view.getByRole("alert").textContent).toContain("Permission denied");
  const before = read.mock.calls.length;
  fireEvent.click(view.getByRole("button", { name: "Retry" }));
  flush();
  expect(read.mock.calls.length).toBe(before + 1);
});
