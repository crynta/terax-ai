import { Toaster, toast } from "@/ui/sonner";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("@/features/theme/ThemeProvider", () => ({
  useTheme: () => ({ resolvedMode: "dark" }),
}));

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
});

function advance(ms: number) {
  vi.advanceTimersByTime(ms);
  flush();
}

afterEach(() => {
  cleanup();
  toast.dismiss();
  advance(200);
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("keeps the announcement region mounted and loads the stack only for the first toast", async () => {
  const view = render(() => (
    <>
      <button type="button">Return focus</button>
      <Toaster position="top-left" class="custom-toaster" duration={500} />
    </>
  ));
  const region = view.getByRole("region", { name: "Notifications alt+T" });
  expect(region.getAttribute("aria-live")).toBe("polite");
  await vi.dynamicImportSettled();
  expect(view.queryByRole("list")).toBeNull();

  const previous = view.getByRole("button", { name: "Return focus" });
  previous.focus();
  const id = toast.info("First announcement");
  flush();
  expect(view.queryByRole("list")).toBeNull();
  await vi.dynamicImportSettled();
  flush();

  expect(view.getByRole("region", { name: "Notifications alt+T" })).toBe(
    region,
  );
  const stack = view.getByRole("list");
  expect(region.contains(view.getByText("First announcement"))).toBe(true);
  expect(stack.classList.contains("custom-toaster")).toBe(true);
  expect(stack.getAttribute("data-y")).toBe("top");
  fireEvent.keyDown(document, { altKey: true, code: "KeyT" });
  expect(document.activeElement).toBe(stack);
  fireEvent.keyDown(document, { code: "Escape" });
  expect(document.activeElement).toBe(previous);
  flush();

  advance(499);
  expect(view.getByText("First announcement")).toBeTruthy();
  advance(201);
  expect(view.queryByText("First announcement")).toBeNull();
  expect(view.getByRole("list")).toBe(stack);
  toast.dismiss(id);
});

it("skips numeric IDs occupied by active and closing notices", () => {
  toast("First", { id: 1, duration: Infinity });
  toast("Closing", { id: 2, duration: Infinity });
  toast.dismiss(2);
  const id = toast("Automatic", { duration: Infinity });
  const view = render(() => <Toaster />);

  expect(id).toBe(3);
  expect(view.getByText("First")).toBeTruthy();
  expect(view.getByText("Closing")).toBeTruthy();
  expect(view.getByText("Automatic")).toBeTruthy();
  advance(200);
  expect(view.queryByText("Closing")).toBeNull();
  expect(view.getByText("Automatic")).toBeTruthy();
});

it("replays a notice created before mount and expires it after its full duration", () => {
  const onAutoClose = vi.fn();
  toast.success("Copied", { duration: 1000, onAutoClose });
  const view = render(() => <Toaster />);
  expect(view.getByText("Copied")).toBeTruthy();
  expect(view.getByRole("list").getAttribute("data-theme")).toBe("dark");

  advance(999);
  expect(onAutoClose).not.toHaveBeenCalled();
  advance(1);
  expect(onAutoClose).toHaveBeenCalledOnce();
  advance(200);
  expect(view.queryByText("Copied")).toBeNull();
});

it("preserves time spent outside the expanded stack", () => {
  toast.message("Build finished", { duration: 1000 });
  const view = render(() => <Toaster />);
  expect(view.getByText("Build finished")).toBeTruthy();

  advance(400);
  const stack = view.getByRole("list");
  fireEvent.mouseEnter(stack);
  flush();
  advance(2000);
  expect(view.getByText("Build finished")).toBeTruthy();

  fireEvent.mouseLeave(stack);
  flush();
  advance(599);
  expect(view.getByText("Build finished")).toBeTruthy();
  advance(201);
  expect(view.queryByText("Build finished")).toBeNull();
});

it("updates a persistent id, keeps a prevented action open, and executes cancel once", () => {
  const action = vi.fn((event: MouseEvent) => event.preventDefault());
  const cancel = vi.fn();
  toast.warning("Replacing file", {
    id: "conflict",
    duration: Infinity,
    action: { label: "Overwrite", onClick: action },
    cancel: { label: "Skip", onClick: cancel },
  });
  const view = render(() => <Toaster />);

  toast.error("Could not replace file", {
    id: "conflict",
    description: "The file is locked",
  });
  advance(50_000);
  expect(view.queryByText("Replacing file")).toBeNull();
  expect(view.getByText("The file is locked")).toBeTruthy();

  fireEvent.click(view.getByRole("button", { name: "Overwrite" }));
  advance(200);
  expect(action).toHaveBeenCalledOnce();
  expect(view.getByText("Could not replace file")).toBeTruthy();
  fireEvent.click(view.getByRole("button", { name: "Skip" }));
  advance(200);
  expect(cancel).toHaveBeenCalledOnce();
  expect(view.queryByText("Could not replace file")).toBeNull();
});

it("dismisses a notice once and does not remove a replacement posted during its exit", () => {
  const onDismiss = vi.fn();
  const id = toast.error("Output paused", { id: "output", onDismiss });
  const view = render(() => <Toaster />);
  toast.dismiss(id);
  toast.dismiss(id);
  toast.info("Output resumed", { id });
  advance(200);
  expect(onDismiss).toHaveBeenCalledOnce();
  expect(view.queryByText("Output paused")).toBeNull();
  expect(view.getByText("Output resumed")).toBeTruthy();
});

it("dismisses a bottom-right toast when swiped out toward the right edge", () => {
  const onDismiss = vi.fn();
  toast.warning("Disk full", { duration: Infinity, onDismiss });
  const view = render(() => <Toaster position="bottom-right" />);
  const notice = view.getByRole("listitem");
  fireEvent.pointerDown(notice, {
    pointerId: 1,
    button: 0,
    clientX: 30,
    clientY: 15,
  });
  fireEvent.pointerMove(notice, { pointerId: 1, clientX: 90, clientY: 15 });
  fireEvent.pointerUp(notice, { pointerId: 1, clientX: 90, clientY: 15 });
  advance(200);
  expect(onDismiss).toHaveBeenCalledOnce();
  expect(view.queryByText("Disk full")).toBeNull();
});
