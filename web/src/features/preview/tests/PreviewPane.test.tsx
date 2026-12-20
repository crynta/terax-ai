import { PreviewPane } from "@/features/preview/PreviewPane";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { openUrl } from "@tauri-apps/plugin-opener";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: vi.fn(async () => {}),
}));

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

function pane(initial = "") {
  const [url, setUrl] = createSignal(initial);
  const [visible, show] = createSignal(true);
  const ui = render(() => (
    <PreviewPane url={url()} visible={visible()} onUrlChange={setUrl} />
  ));
  flush();
  return {
    ...ui,
    url,
    setUrl,
    show,
    frame: () => ui.container.querySelector("iframe"),
  };
}

it.each([{ isComposing: true }, { keyCode: 229 }])(
  "keeps the preview draft and focus during composition (%o)",
  (composition) => {
    const ui = pane();
    const input = ui.getByPlaceholderText("http://localhost:3000");
    fireEvent.input(input, { target: { value: "localhost:4321" } });
    flush();
    for (const key of ["Enter", "Escape"]) {
      expect(fireEvent.keyDown(input, { key, ...composition })).toBe(true);
      flush();
      expect(ui.url()).toBe("");
      expect(document.activeElement).toBe(input);
      expect((input as HTMLInputElement).value).toBe("localhost:4321");
    }
    fireEvent.keyDown(input, { key: "Enter" });
    flush();
    expect(ui.url()).toBe("http://localhost:4321");
  },
);

it("focuses a blank address, submits a normalized URL and reloads an unchanged URL in a fresh sandbox", () => {
  const ui = pane();
  const input = ui.getByPlaceholderText("http://localhost:3000");
  expect(document.activeElement).toBe(input);
  fireEvent.input(input, { target: { value: "localhost:4321" } });
  flush();
  fireEvent.keyDown(input, { key: "Enter" });
  flush();
  const frame = ui.frame();
  expect(frame?.src).toBe("http://localhost:4321/");
  expect(frame?.getAttribute("referrerpolicy")).toBe("no-referrer");
  expect(frame?.getAttribute("sandbox")?.split(" ")).toEqual([
    "allow-scripts",
    "allow-same-origin",
    "allow-forms",
    "allow-popups",
    "allow-popups-to-escape-sandbox",
    "allow-downloads",
  ]);
  fireEvent.click(ui.getByText("Open in browser"));
  expect(openUrl).toHaveBeenCalledWith("http://localhost:4321");
  fireEvent.click(ui.getByLabelText("Dismiss cookie sign-in notice"));
  flush();
  expect(ui.queryByRole("note")).toBeNull();
  fireEvent.keyDown(input, { key: "Enter" });
  flush();
  expect(ui.frame()).not.toBe(frame);
  ui.setUrl("https://example.org");
  flush();
  expect((input as HTMLInputElement).value).toBe("https://example.org");
  expect(ui.getByText(/public sites refuse to embed/)).toBeTruthy();
});

it.each([
  "http://asset.localhost/file",
  "http://terax-state.localhost./poll",
  "http://terax-pty.localhost",
  "https://user@localhost",
  "file:///example.html",
  location.origin,
])("rejects restricted destination %s", (url) => {
  const ui = pane(url);
  expect(ui.frame()).toBeNull();
  expect(ui.getByText("This URL cannot be loaded in preview.")).toBeTruthy();
  expect(
    (ui.getByTitle("Open in system browser") as HTMLButtonElement).disabled,
  ).toBe(true);
});

it("retains the frame during a brief tab switch and releases it after thirty seconds hidden", () => {
  vi.useFakeTimers();
  const ui = pane("http://localhost:5173");
  const frame = ui.frame();
  ui.show(false);
  flush();
  vi.advanceTimersByTime(29_999);
  flush();
  expect(ui.frame()).toBe(frame);
  ui.show(true);
  flush();
  vi.advanceTimersByTime(30_000);
  flush();
  expect(ui.frame()).toBe(frame);
  ui.show(false);
  flush();
  vi.advanceTimersByTime(30_000);
  flush();
  expect(ui.frame()).toBeNull();
  ui.show(true);
  flush();
  expect(ui.frame()?.src).toBe(frame?.src);
  expect(ui.frame()).not.toBe(frame);
});

it("probes only the selected preset and leaves the URL alone if the port is unavailable", async () => {
  const probe = vi.fn().mockRejectedValue(new Error("offline"));
  vi.stubGlobal("fetch", probe);
  const ui = pane();
  fireEvent.click(ui.getByTitle("Common dev-server ports"));
  flush();
  expect(probe).not.toHaveBeenCalled();
  const button = await screen.findByRole("menuitem", { name: /Astro/ });
  fireEvent.click(button);
  await ui.findByText("No server listening on :4321.");
  expect(ui.url()).toBe("");
  probe.mockResolvedValue({});
  fireEvent.click(button);
  await vi.waitFor(() =>
    expect(ui.frame()?.src).toBe("http://localhost:4321/"),
  );
  expect(probe).toHaveBeenCalledTimes(2);
});
