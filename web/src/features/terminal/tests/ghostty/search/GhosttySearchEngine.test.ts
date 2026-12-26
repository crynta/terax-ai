import { requestTerminalFrame } from "@/features/terminal/ghostty/terminalAnimationFrame";
import { describe, expect, it, vi } from "vitest";
import type {
  GhosttySearchStatus,
  GhosttyTerminalModelApi,
} from "../../../ghostty/GhosttyTerminalModel";
import { GhosttySearchEngine } from "../../../ghostty/search/GhosttySearchEngine";

const pendingStatus: GhosttySearchStatus = {
  active: true,
  pending: true,
  complete: false,
  generation: 1,
  totalMatches: 1,
  selectedIndex: -1,
};

const completeStatus: GhosttySearchStatus = {
  active: true,
  pending: false,
  complete: true,
  generation: 1,
  totalMatches: 2,
  selectedIndex: -1,
};

describe("GhosttySearchEngine", () => {
  it("renders block matches without starting a whole-terminal search", () => {
    let active = true;
    const model = {
      cols: 5,
      rows: 1,
      blockSearchActive: () => active,
      searchViewportMatches: () => [
        { row: 0, startColumn: 1, endColumn: 4, selected: true },
      ],
      setSearchQuery: vi.fn(),
    } as unknown as GhosttyTerminalModelApi;
    const controller = new GhosttySearchEngine(
      model,
      vi.fn(),
      requestTerminalFrame,
    );
    controller.refresh();
    expect(controller.matchAt(0, 2)).toBe(2);
    expect(model.setSearchQuery).not.toHaveBeenCalled();
    active = false;
    controller.refresh();
    expect(controller.matchAt(0, 2)).toBe(0);
    controller.dispose();
  });
  it("exposes the highlight mask with a revision that moves only when cells change", () => {
    let spans = [{ row: 0, startColumn: 1, endColumn: 3, selected: false }];
    const model = {
      cols: 6,
      rows: 2,
      blockSearchActive: () => true,
      searchViewportMatches: () => spans,
    } as unknown as GhosttyTerminalModelApi;
    const controller = new GhosttySearchEngine(
      model,
      vi.fn(),
      requestTerminalFrame,
    );
    expect(controller.viewportMaskBytes()).toBeNull();
    controller.refreshOverlay();
    const revision = controller.maskRevision;
    expect([...(controller.viewportMaskBytes() ?? [])]).toEqual([
      0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ]);
    for (let frame = 0; frame < 50; frame += 1) controller.refreshOverlay();
    expect(controller.maskRevision).toBe(revision);

    spans = [{ row: 1, startColumn: 0, endColumn: 2, selected: true }];
    controller.refreshOverlay();
    expect(controller.maskRevision).toBe(revision + 1);
    expect([...(controller.viewportMaskBytes() ?? [])].slice(6)).toEqual([
      2, 2, 0, 0, 0, 0,
    ]);

    spans = [];
    controller.refreshOverlay();
    expect(controller.viewportMaskBytes()).toBeNull();
    expect(controller.maskRevision).toBe(revision + 2);
    controller.dispose();
    expect(controller.viewportMaskBytes()).toBeNull();
  });

  it.each([false, true])(
    "restores the native search without resetting or skipping a match (pending: %s)",
    (pending) => {
      let complete = !pending;
      const model = {
        cols: 2,
        rows: 1,
        setSearchQuery: vi.fn(() => pendingStatus),
        stepSearch: vi.fn(() => (complete ? completeStatus : pendingStatus)),
        selectSearchMatch: vi.fn(() => ({
          ...completeStatus,
          selectedIndex: 0,
        })),
        searchViewportMatches: vi.fn(() => [
          { row: 0, startColumn: 0, endColumn: 1, selected: complete },
        ]),
        clearSearch: vi.fn(),
      } as unknown as GhosttyTerminalModelApi;
      const scheduler = () => vi.fn();
      const previous = new GhosttySearchEngine(model, vi.fn(), scheduler);
      previous.findNext("x");
      const snapshot = previous.snapshot();
      previous.dispose();
      complete = true;
      const replacement = new GhosttySearchEngine(model, vi.fn(), scheduler);
      replacement.restore(snapshot);
      expect(model.setSearchQuery).toHaveBeenCalledOnce();
      expect(model.selectSearchMatch).toHaveBeenCalledOnce();
      expect(replacement.matchAt(0, 0)).toBe(2);
      replacement.findNext("x");
      expect(model.setSearchQuery).toHaveBeenCalledOnce();
      expect(model.selectSearchMatch).toHaveBeenCalledTimes(2);
      replacement.dispose();
      expect(model.clearSearch).not.toHaveBeenCalled();
    },
  );

  it("steps incrementally and retains only viewport match cells", () => {
    const callbacks = new Set<() => void>();
    let selected = false;
    const model = {
      cols: 5,
      rows: 2,
      setSearchQuery: vi.fn(() => pendingStatus),
      stepSearch: vi
        .fn<() => GhosttySearchStatus>()
        .mockReturnValueOnce(pendingStatus)
        .mockReturnValue(completeStatus),
      selectSearchMatch: vi.fn(() => {
        selected = true;
        return { ...completeStatus, selectedIndex: 0 };
      }),
      searchViewportMatches: vi.fn(() => [
        { row: 1, startColumn: 1, endColumn: 4, selected },
      ]),
      clearSearch: vi.fn(),
    } as unknown as GhosttyTerminalModelApi;
    const onChange = vi.fn();
    const controller = new GhosttySearchEngine(model, onChange, (step) => {
      callbacks.add(step);
      return () => callbacks.delete(step);
    });

    controller.onMatches = vi.fn();
    expect(controller.findNext("agent")).toBe(true);
    expect(model.stepSearch).toHaveBeenCalledWith(256);
    expect(controller.onMatches).toHaveBeenLastCalledWith(undefined);
    expect(controller.matchAt(1, 2)).toBe(1);
    expect(callbacks.size).toBe(1);

    const callback = callbacks.values().next().value;
    expect(callback).toBeTypeOf("function");
    callback?.();

    expect(model.selectSearchMatch).toHaveBeenCalledWith("next");
    expect(controller.matchAt(1, 2)).toBe(2);
    expect(controller.matchAt(0, 2)).toBe(0);
    expect(onChange).toHaveBeenCalledTimes(2);
    expect(controller.onMatches).toHaveBeenLastCalledWith({
      query: "agent",
      current: 1,
      total: 2,
    });
    controller.clearDecorations();
    expect(controller.onMatches).toHaveBeenLastCalledWith(undefined);
  });

  it("coalesces streaming invalidations and cancels work when hidden or disposed", () => {
    let callback: (() => void) | null = null;
    const scheduler = vi.fn((next: () => void) => {
      callback = next;
      return () => {
        callback = null;
      };
    });
    const model = {
      cols: 2,
      rows: 1,
      setSearchQuery: vi.fn(() => completeStatus),
      stepSearch: vi.fn(() => completeStatus),
      selectSearchMatch: vi.fn(() => completeStatus),
      searchViewportMatches: vi.fn(() => []),
    } as unknown as GhosttyTerminalModelApi;
    const controller = new GhosttySearchEngine(model, vi.fn(), scheduler);
    controller.invalidate();
    expect(scheduler).not.toHaveBeenCalled();
    controller.findNext("agent");
    vi.mocked(model.stepSearch).mockClear();
    vi.mocked(model.searchViewportMatches).mockClear();
    for (let index = 0; index < 1_000; index++) controller.invalidate();
    expect(scheduler).toHaveBeenCalledOnce();
    expect(model.stepSearch).not.toHaveBeenCalled();
    expect(model.searchViewportMatches).not.toHaveBeenCalled();
    const run = callback as (() => void) | null;
    run?.();
    expect(model.stepSearch).toHaveBeenCalledOnce();
    expect(model.searchViewportMatches).toHaveBeenCalledOnce();
    controller.invalidate();
    controller.suspend();
    expect(callback).toBeNull();
    scheduler.mockClear();
    controller.invalidate();
    expect(scheduler).not.toHaveBeenCalled();
    controller.resume();
    controller.invalidate();
    controller.dispose();
    expect(callback).toBeNull();
  });

  it("selects the result when the native reply arrives without an animation frame", () => {
    vi.useFakeTimers();
    const request = vi.fn((_callback: FrameRequestCallback) => 12);
    vi.stubGlobal("requestAnimationFrame", request);
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const model = {
      cols: 5,
      rows: 1,
      setSearchQuery: () => pendingStatus,
      stepSearch: vi
        .fn()
        .mockReturnValueOnce(pendingStatus)
        .mockReturnValue(completeStatus),
      selectSearchMatch: vi.fn(() => ({ ...completeStatus, selectedIndex: 0 })),
      searchViewportMatches: () => [],
    } as unknown as GhosttyTerminalModelApi;
    const search = new GhosttySearchEngine(
      model,
      vi.fn(),
      requestTerminalFrame,
    );
    try {
      search.findNext("ready");
      search.invalidate();
      expect(request).toHaveBeenCalledOnce();
      expect(model.selectSearchMatch).not.toHaveBeenCalled();
      vi.advanceTimersByTime(250);
      expect(model.selectSearchMatch).toHaveBeenCalledExactlyOnceWith("next");
      request.mock.calls[0][0](310);
      vi.advanceTimersByTime(1000);
      expect(model.stepSearch).toHaveBeenCalledTimes(2);
      search.invalidate();
      search.suspend();
      vi.advanceTimersByTime(1000);
      expect(model.stepSearch).toHaveBeenCalledTimes(2);
    } finally {
      search.dispose();
      vi.unstubAllGlobals();
      vi.useRealTimers();
    }
  });

  it("cancels pending work and clears Ghostty search state", () => {
    const cancel = vi.fn();
    const model = {
      cols: 1,
      rows: 1,
      setSearchQuery: vi.fn(() => pendingStatus),
      stepSearch: vi.fn(() => pendingStatus),
      searchViewportMatches: vi.fn(() => []),
      clearSearch: vi.fn(),
    } as unknown as GhosttyTerminalModelApi;
    const controller = new GhosttySearchEngine(model, vi.fn(), () => cancel);

    controller.findPrevious("x");
    controller.clearDecorations();

    expect(cancel).toHaveBeenCalledOnce();
    expect(model.clearSearch).toHaveBeenCalledOnce();
  });
});
