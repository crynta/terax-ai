import { commands } from "@/core/commands";
import { previewRegistry } from "@/features/preview/registry";
import { createRoot } from "solid-js";
import { expect, it, vi } from "vitest";

it("opens Markdown rendered and editable files through the same workspace lifecycle", async () => {
  const open = vi.spyOn(commands, "workspaceCommand").mockResolvedValue(17);
  const { registry, dispose } = createRoot((dispose) => ({
    registry: previewRegistry({
      spaceId: () => "work",
      workspace: () => ({ kind: "local" }),
      root: () => "/work",
    }),
    dispose,
  }));
  try {
    await expect(registry.openFile("/work/README.md")).resolves.toBe(17);
    expect(open).toHaveBeenLastCalledWith({
      kind: "openTab",
      tab: { kind: "markdown", path: "/work/README.md" },
      spaceId: "work",
      activate: true,
    });
    await expect(registry.openFile("/work/index.html", false)).resolves.toBe(
      17,
    );
    expect(open).toHaveBeenLastCalledWith({
      kind: "openTab",
      tab: { kind: "editor", path: "/work/index.html", pin: false },
      spaceId: "work",
      activate: true,
    });
  } finally {
    dispose();
    open.mockRestore();
  }
});
