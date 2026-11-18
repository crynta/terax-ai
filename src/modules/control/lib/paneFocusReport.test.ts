import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createPaneFocusReporter } from "./paneFocusReport";

describe("createPaneFocusReporter", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("reports a pane once it has stayed in front", () => {
    const report = vi.fn();
    const reporter = createPaneFocusReporter(report, 1_000);
    reporter.update(7, true);
    vi.advanceTimersByTime(999);
    expect(report).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(report).toHaveBeenCalledWith(7);
  });

  it("reports nothing for panes passed on the way", () => {
    const report = vi.fn();
    const reporter = createPaneFocusReporter(report, 1_000);
    reporter.update(1, true);
    vi.advanceTimersByTime(400);
    reporter.update(2, true);
    vi.advanceTimersByTime(400);
    reporter.update(3, true);
    vi.advanceTimersByTime(1_000);
    expect(report.mock.calls).toEqual([[3]]);
  });

  it("waits for the window and reports again when the pane comes back", () => {
    const report = vi.fn();
    const reporter = createPaneFocusReporter(report, 1_000);
    reporter.update(5, false);
    vi.advanceTimersByTime(2_000);
    expect(report).not.toHaveBeenCalled();
    reporter.update(5, true);
    vi.advanceTimersByTime(1_000);
    reporter.update(5, true);
    vi.advanceTimersByTime(5_000);
    expect(report.mock.calls).toEqual([[5]]);
    reporter.update(5, false);
    reporter.update(5, true);
    vi.advanceTimersByTime(1_000);
    expect(report.mock.calls).toEqual([[5], [5]]);
  });

  it("drops a pending report on blur, on no pane and on dispose", () => {
    const report = vi.fn();
    const reporter = createPaneFocusReporter(report, 1_000);
    reporter.update(4, true);
    reporter.update(4, false);
    reporter.update(null, true);
    reporter.update(6, true);
    reporter.dispose();
    vi.advanceTimersByTime(5_000);
    expect(report).not.toHaveBeenCalled();
  });
});
