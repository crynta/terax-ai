import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
  type ResizablePanelHandle,
} from "@/ui/resizable/Resizable";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1000);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(1000);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("applies controlled layout replacements without reporting a user edit", async () => {
  const [layout, setLayout] = createSignal({ left: 60, right: 40 });
  const commit = vi.fn();
  const { getByRole } = render(() => (
    <ResizablePanelGroup layout={layout()} onLayoutChanged={commit}>
      <ResizablePanel id="left" />
      <ResizableHandle />
      <ResizablePanel id="right" />
    </ResizablePanelGroup>
  ));
  await Promise.resolve();
  flush();
  const divider = getByRole("separator");
  expect(divider.getAttribute("aria-valuenow")).toBe("60");
  fireEvent.keyDown(divider, { key: "ArrowRight" });
  expect(commit).toHaveBeenLastCalledWith(
    { left: 65, right: 35 },
    { isUserInteraction: true },
  );
  setLayout({ left: 42, right: 58 });
  flush();
  expect(divider.getAttribute("aria-valuenow")).toBe("42");
  expect(commit).toHaveBeenLastCalledWith(
    { left: 42, right: 58 },
    { isUserInteraction: false },
  );
});

it("applies pixel limits, collapses, restores and marks keyboard layout commits", async () => {
  let panel!: ResizablePanelHandle;
  const commit = vi.fn();
  const captureSize = vi.fn();
  const keyDown = vi.fn();
  const keyUp = vi.fn();
  const { getByRole } = render(() => (
    <ResizablePanelGroup onLayoutChanged={commit}>
      <ResizablePanel
        id="sidebar"
        defaultSize="260px"
        minSize="220px"
        maxSize="480px"
        collapsible
        panelRef={(handle) => {
          panel = handle;
        }}
      />
      <ResizableHandle
        elementRef={(element) => {
          element.addEventListener(
            "keydown",
            () => captureSize(panel.getSize()),
            { capture: true },
          );
        }}
        onKeyDown={keyDown}
        onKeyUp={keyUp}
      />
      <ResizablePanel id="workspace" defaultSize="78%" minSize="30%" />
    </ResizablePanelGroup>
  ));
  await Promise.resolve();
  flush();

  const divider = getByRole("separator");
  expect(divider.getAttribute("aria-orientation")).toBe("vertical");
  expect(divider.getAttribute("aria-controls")).toBe("sidebar");
  expect(panel.getSize()).toEqual({ asPercentage: 25, inPixels: 250 });
  expect(commit).toHaveBeenLastCalledWith(
    { sidebar: 25, workspace: 75 },
    { isUserInteraction: false },
  );

  fireEvent.keyDown(divider, { key: "End" });
  fireEvent.keyUp(divider, { key: "End" });
  flush();
  expect(captureSize).toHaveBeenCalledExactlyOnceWith({
    asPercentage: 25,
    inPixels: 250,
  });
  expect(keyDown).toHaveBeenCalledOnce();
  expect(keyUp).toHaveBeenCalledOnce();
  expect(panel.getSize().inPixels).toBe(480);
  expect(divider.getAttribute("aria-valuenow")).toBe("48");
  expect(commit).toHaveBeenLastCalledWith(
    { sidebar: 48, workspace: 52 },
    { isUserInteraction: true },
  );

  fireEvent.keyDown(divider, { key: "Home" });
  flush();
  expect(panel.isCollapsed()).toBe(true);
  fireEvent.keyDown(divider, { key: "ArrowRight" });
  expect(panel.getSize().inPixels).toBe(220);
  fireEvent.keyDown(divider, { key: "ArrowLeft" });
  expect(panel.isCollapsed()).toBe(true);
  fireEvent.keyDown(divider, { key: "Enter" });
  expect(panel.getSize().inPixels).toBe(220);
  panel.resize("480px");
  panel.collapse();
  panel.expand();
  expect(panel.getSize().inPixels).toBe(480);
  expect(commit).toHaveBeenLastCalledWith(
    { sidebar: 48, workspace: 52 },
    { isUserInteraction: false },
  );
});

it("updates live during a pointer drag and commits once on cancellation", async () => {
  const change = vi.fn();
  const commit = vi.fn();
  const dragging = vi.fn();
  const { getAllByRole } = render(() => (
    <ResizablePanelGroup
      orientation="vertical"
      onLayoutChange={change}
      onLayoutChanged={commit}
    >
      <ResizablePanel id="top" minSize="20%" />
      <ResizableHandle onDragging={dragging} />
      <ResizablePanel id="middle" minSize="20%" />
      <ResizableHandle />
      <ResizablePanel id="bottom" minSize="20%" />
    </ResizablePanelGroup>
  ));
  await Promise.resolve();
  flush();
  const [first, second] = getAllByRole("separator");
  expect(first.getAttribute("aria-orientation")).toBe("horizontal");
  fireEvent.keyDown(first, { key: "F6" });
  expect(document.activeElement).toBe(second);

  commit.mockClear();
  fireEvent.pointerDown(first, { button: 0, clientY: 300, pointerId: 1 });
  fireEvent.pointerMove(window, { clientY: 500, pointerId: 1 });
  flush();
  const [layout] = change.mock.lastCall ?? [];
  expect(layout.top).toBeCloseTo(53.333);
  expect(layout.middle).toBeCloseTo(20);
  expect(layout.bottom).toBeCloseTo(26.667);
  expect(commit).not.toHaveBeenCalled();
  expect(first.getAttribute("data-separator")).toBe("active");

  fireEvent.pointerCancel(window, { pointerId: 1 });
  flush();
  expect(dragging.mock.calls).toEqual([[true], [false]]);
  expect(commit).toHaveBeenCalledExactlyOnceWith(layout, {
    isUserInteraction: true,
  });
  fireEvent.pointerMove(window, { clientY: 600, pointerId: 1 });
  expect(change.mock.lastCall?.[0]).toEqual(layout);

  commit.mockClear();
  fireEvent.pointerDown(first, { button: 0, clientY: 500, pointerId: 2 });
  fireEvent.pointerMove(window, { clientY: 300, pointerId: 2 });
  fireEvent.pointerMove(window, { clientY: 500, pointerId: 2 });
  fireEvent.pointerUp(window, { clientY: 500, pointerId: 2 });
  expect(change.mock.lastCall?.[0]).toEqual(layout);
  expect(commit).not.toHaveBeenCalled();
});
