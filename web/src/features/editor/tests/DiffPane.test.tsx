import { AiDiffPane } from "@/features/editor/DiffPane";
import type { DiffSearch } from "@/features/panes";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { mockEditorRange } from "./mockEditorRange";

vi.mock("@/core/fonts", () => ({ detectMonoFontFamily: () => "monospace" }));
vi.mock("@/core/state", () => ({
  useTopic: () => ({
    value: { originalContent: "before\n", proposedContent: "after\n" },
  }),
}));
vi.mock("@/features/editor/editorPreferences", async (original) => {
  const module =
    await original<typeof import("@/features/editor/editorPreferences")>();
  return {
    ...module,
    useEditorPreferences: () => () => module.defaultEditorPreferences,
  };
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("surfaces a failed review decision and leaves the pending status intact", async () => {
  const review = vi.fn(async () => {
    throw new Error("The displaced version was preserved");
  });
  const view = render(() => (
    <AiDiffPane
      tab={{
        kind: "ai-diff",
        id: 1,
        title: "Review",
        cold: false,
        path: "app.txt",
        approvalId: "approve-1",
        status: "pending",
        isNewFile: false,
      }}
      review={review}
    />
  ));
  fireEvent.click(view.getByRole("button", { name: "Accept" }));
  expect(await view.findByRole("alert")).toHaveProperty(
    "textContent",
    "Error: The displaced version was preserved",
  );
  expect(review).toHaveBeenCalledWith("approve-1", true);
  expect(view.getByText("Pending review")).toBeDefined();
});

it("registers the proposed file for read-only find and releases its view on unmount", async () => {
  mockEditorRange();
  let capabilities: DiffSearch | undefined;
  const release = vi.fn();
  const ui = render(() => (
    <AiDiffPane
      tab={{
        kind: "ai-diff",
        id: 2,
        title: "Review",
        cold: false,
        path: "app.txt",
        approvalId: "approve-2",
        status: "pending",
        isNewFile: false,
      }}
      registerCapabilities={(value) => {
        capabilities = value;
        return release;
      }}
    />
  ));
  await vi.waitFor(() => expect(capabilities?.search.kind).toBe("editor"));
  capabilities?.search.open();
  flush();
  const field = ui.getByRole("textbox", { name: "Find" });
  expect(document.activeElement).toBe(field);
  expect(field.getAttribute("placeholder")).toBe("Find in modified file");
  expect(ui.queryByRole("button", { name: "Toggle replace" })).toBeNull();
  fireEvent.input(field, { target: { value: "before" } });
  flush();
  expect(ui.getByRole("status").textContent).toBe(
    "No matches in modified file",
  );
  fireEvent.input(field, { target: { value: "after" } });
  flush();
  expect(ui.getByRole("status").textContent).toBe("1 of 1");
  ui.unmount();
  expect(release).toHaveBeenCalledOnce();
});
