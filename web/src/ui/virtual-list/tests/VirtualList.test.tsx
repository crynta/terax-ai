import {
  VirtualList,
  type VirtualListHandle,
} from "@/ui/virtual-list/VirtualList";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

let deliver: ResizeObserverCallback;
const rows = Array.from({ length: 100 }, (_, index) => `Row ${index}`);

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: ResizeObserverCallback) {
        deliver = callback;
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(40);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("keeps a single keyed item mounted across the viewport in either direction", () => {
  const [key, setKey] = createSignal<string | undefined>("Row 0");
  let list!: VirtualListHandle;
  const ui = render(() => (
    <VirtualList
      items={rows}
      getKey={(row) => row}
      rowHeight={10}
      overscan={0}
      keepMountedKey={key()}
      listRef={(handle) => {
        list = handle;
      }}
    >
      {(row) => row}
    </VirtualList>
  ));
  flush();
  const original = ui.getByText("Row 0");
  list.scrollToIndex(50, { align: "start" });
  flush();
  expect(ui.getByText("Row 0")).toBe(original);
  expect(ui.queryByText("Row 1")).toBeNull();
  setKey("Row 99");
  flush();
  expect(ui.queryByText("Row 0")).toBeNull();
  const last = ui.getByText("Row 99");
  list.scrollToIndex(99);
  flush();
  expect(ui.getByText("Row 99")).toBe(last);
  setKey(undefined);
  list.scrollToIndex(0);
  flush();
  expect(ui.queryByText("Row 99")).toBeNull();
});

it("windows fixed rows, overscans, and scrolls to an index on demand", () => {
  let list!: VirtualListHandle;
  const { getByText, queryByText, getByTestId } = render(() => (
    <VirtualList
      data-testid="scroll"
      items={rows}
      getKey={(row) => row}
      rowHeight={10}
      overscan={2}
      listRef={(handle) => {
        list = handle;
      }}
    >
      {(row) => row}
    </VirtualList>
  ));
  flush();
  expect(getByText("Row 0")).toBeTruthy();
  expect(getByText("Row 5")).toBeTruthy();
  expect(queryByText("Row 10")).toBeNull();

  list.scrollToIndex(51, { align: "start" });
  flush();
  expect(getByTestId("scroll").scrollTop).toBe(510);
  expect(getByText("Row 49")).toBeTruthy();
  expect(getByText("Row 51").style.transform).toBe("translateY(510px)");
  expect(queryByText("Row 0")).toBeNull();

  list.scrollToIndex(52);
  flush();
  expect(getByTestId("scroll").scrollTop).toBe(510);
  list.scrollToIndex(90, { align: "end" });
  flush();
  expect(getByTestId("scroll").scrollTop).toBe(870);
  expect(getByText("Row 90")).toBeTruthy();
});

it("anchors the visible key when measurements or rows above it change", () => {
  vi.useFakeTimers();
  const estimate = vi.fn(() => 10);
  const [items, setItems] = createSignal(rows);
  const { getByText, getByTestId } = render(() => (
    <VirtualList
      data-testid="scroll"
      items={items()}
      getKey={(row) => row}
      rowHeight={estimate}
      measure
      overscan={3}
    >
      {(row) => row}
    </VirtualList>
  ));
  flush();

  const viewport = getByTestId("scroll");
  viewport.scrollTop = 35;
  fireEvent.scroll(viewport);
  flush();
  const anchor = getByText("Row 3");
  const measured = getByText("Row 1");
  const bounds = vi.spyOn(measured, "getBoundingClientRect");
  const entries = [{ target: measured } as unknown as ResizeObserverEntry];
  estimate.mockClear();
  bounds.mockReturnValue(new DOMRect(0, 0, 100, 10));
  deliver(entries, {} as ResizeObserver);
  vi.advanceTimersToNextFrame();
  flush();
  expect(estimate).not.toHaveBeenCalled();
  expect(viewport.scrollTop).toBe(35);

  bounds.mockReturnValue(new DOMRect(0, 0, 100, 24));
  deliver(entries, {} as ResizeObserver);
  vi.advanceTimersToNextFrame();
  flush();
  expect(viewport.scrollTop).toBe(49);
  expect(anchor.style.transform).toBe("translateY(44px)");

  setItems(["Prepended", ...rows]);
  flush();
  expect(getByText("Row 3")).toBe(anchor);
  expect(anchor.style.transform).toBe("translateY(54px)");
  expect(viewport.scrollTop).toBe(59);
});
