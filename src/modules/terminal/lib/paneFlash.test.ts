import { beforeEach, describe, expect, it } from "vitest";
import { flashPane, usePaneFlashStore } from "./paneFlash";

describe("pane flash store", () => {
  beforeEach(() => usePaneFlashStore.setState({ flashes: {} }));

  it("restarts a repeated flash and clears only the one that ended", () => {
    flashPane(4, "input");
    const first = usePaneFlashStore.getState().flashes[4];
    flashPane(4, "done");
    const second = usePaneFlashStore.getState().flashes[4];
    expect(second.tone).toBe("done");
    expect(second.key).not.toBe(first.key);

    usePaneFlashStore.getState().clear(4, first.key);
    expect(usePaneFlashStore.getState().flashes[4]).toBe(second);
    usePaneFlashStore.getState().clear(4, second.key);
    expect(usePaneFlashStore.getState().flashes[4]).toBeUndefined();
  });
});
