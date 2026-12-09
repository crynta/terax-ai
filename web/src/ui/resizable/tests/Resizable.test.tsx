import { normalize } from "@/ui/resizable/layout";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
  type ResizablePanelHandle,
} from "@/ui/resizable/Resizable";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

let remeasure: () => void;

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: () => void) {
        remeasure = callback;
      }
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

it("uses the current panel ID when a mounted panel is retargeted", async () => {
  const [id, setId] = createSignal("left");
  const commit = vi.fn();
  const { getByRole, getByText } = render(() => (
    <ResizablePanelGroup
      layout={{
        [id()]: id() === "left" ? 60 : 42,
        right: id() === "left" ? 40 : 58,
      }}
      onLayoutChanged={commit}
    >
      <ResizablePanel id={id()}>Left panel</ResizablePanel>
      <ResizableHandle />
      <ResizablePanel id="right" />
    </ResizablePanelGroup>
  ));
  await Promise.resolve();
  flush();
  const divider = getByRole("separator");
  const panel = getByText("Left panel").closest("[data-panel]");
  expect(divider.getAttribute("aria-controls")).toBe("left");
  expect(divider.getAttribute("aria-valuenow")).toBe("60");

  setId("replacement");
  flush();
  await Promise.resolve();
  flush();
  expect(getByText("Left panel").closest("[data-panel]")).toBe(panel);
  expect(panel?.id).toBe("replacement");
  expect(divider.getAttribute("aria-controls")).toBe("replacement");
  expect(divider.getAttribute("aria-valuenow")).toBe("42");

  fireEvent.keyDown(divider, { key: "ArrowRight" });
  expect(commit).toHaveBeenLastCalledWith(
    { replacement: 47, right: 53 },
    { isUserInteraction: true },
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

it("finds a valid normalization across a collapse gap in either direction", () => {
  expect(
    normalize(
      [50, 50],
      [
        { min: 40, max: 100, collapsed: 0 },
        { min: 65, max: 100 },
      ],
    ),
  ).toEqual([0, 100]);
  expect(
    normalize(
      [0, 100],
      [
        { min: 40, max: 50, collapsed: 0 },
        { min: 30, max: 80 },
      ],
    ),
  ).toEqual([40, 60]);
  expect(
    normalize(
      [0, 100],
      [
        { min: 40, max: 50, collapsed: 0 },
        { min: 30, max: 100 },
      ],
    ),
  ).toEqual([0, 100]);
});

it("publishes reentrant resize notifications in layout order with full panel history", async () => {
  let first!: ResizablePanelHandle;
  let second!: ResizablePanelHandle;
  const commit = vi.fn();
  const change = vi.fn();
  const secondResize = vi.fn();
  render(() => (
    <ResizablePanelGroup onLayoutChange={change} onLayoutChanged={commit}>
      <ResizablePanel
        id="first"
        panelRef={(panel) => {
          first = panel;
        }}
        onResize={(size) => {
          if (size.asPercentage === 60) second.resize("30%");
        }}
      />
      <ResizableHandle />
      <ResizablePanel
        id="second"
        panelRef={(panel) => {
          second = panel;
        }}
        onResize={secondResize}
      />
    </ResizablePanelGroup>
  ));
  await Promise.resolve();
  commit.mockClear();
  change.mockClear();
  secondResize.mockClear();

  first.resize("60%");
  expect(change.mock.calls).toEqual([
    [{ first: 60, second: 40 }],
    [{ first: 70, second: 30 }],
  ]);
  expect(commit.mock.calls).toEqual([
    [{ first: 60, second: 40 }, { isUserInteraction: false }],
    [{ first: 70, second: 30 }, { isUserInteraction: false }],
  ]);
  expect(
    secondResize.mock.calls.map(([size, , previous]) => [
      size.asPercentage,
      previous.asPercentage,
    ]),
  ).toEqual([
    [40, 50],
    [30, 40],
  ]);
});

it.each([true, false])(
  "finishes a drag on remeasurement and only commits a changed layout (%s)",
  async (changed) => {
    const commit = vi.fn();
    const dragging = vi.fn();
    const { getByRole } = render(() => (
      <ResizablePanelGroup onLayoutChanged={commit}>
        <ResizablePanel id="first" />
        <ResizableHandle onDragging={dragging} />
        <ResizablePanel id="second" />
      </ResizablePanelGroup>
    ));
    await Promise.resolve();
    flush();
    const divider = getByRole("separator");
    commit.mockClear();
    const cursor = document.body.style.cursor;
    fireEvent.pointerDown(divider, { button: 0, clientX: 500, pointerId: 1 });
    fireEvent.pointerMove(window, { clientX: 600, pointerId: 1 });
    if (!changed) fireEvent.pointerMove(window, { clientX: 500, pointerId: 1 });
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1200);
    remeasure();
    flush();

    const first = changed ? 60 : 50;
    const layout = { first, second: 100 - first };
    expect(dragging.mock.calls).toEqual([[true], [false]]);
    expect(document.body.style.cursor).toBe(cursor);
    expect(commit.mock.calls).toEqual([
      ...(changed ? [[layout, { isUserInteraction: true }]] : []),
      [layout, { isUserInteraction: false }],
    ]);
    fireEvent.pointerMove(window, { clientX: 900, pointerId: 1 });
    fireEvent.pointerUp(window, { pointerId: 1 });
    flush();
    expect(divider.getAttribute("aria-valuenow")).toBe(String(first));
    expect(commit).toHaveBeenCalledTimes(changed ? 2 : 1);
  },
);
