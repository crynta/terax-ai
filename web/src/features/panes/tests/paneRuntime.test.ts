import { createRoot, flush } from "solid-js";
import { expect, it, vi } from "vitest";
import { createPaneRuntime } from "../paneRuntime";

it("delivers deferred background editor navigation only to the matching tab", () => {
  const { runtime, dispose } = createRoot((dispose) => ({
    runtime: createPaneRuntime(
      () => undefined,
      () => "active",
    ),
    dispose,
  }));
  try {
    const activeJump = vi.fn();
    const backgroundJump = vi.fn();
    runtime.register({
      kind: "editor",
      scope: () => ({ tabId: 8 }),
      capabilities: { jumpTo: activeJump },
    });
    flush();
    runtime.navigateEditor(12, 7, false);
    expect(activeJump).not.toHaveBeenCalled();
    runtime.register({
      kind: "editor",
      scope: () => ({ tabId: 12 }),
      capabilities: { jumpTo: backgroundJump },
    });
    expect(backgroundJump).toHaveBeenCalledExactlyOnceWith(7, undefined, false);
  } finally {
    dispose();
  }
});
