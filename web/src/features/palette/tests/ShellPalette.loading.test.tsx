import { ShellPalette } from "@/features/palette/ShellPalette";
import { render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { expect, it, vi } from "vitest";

const gate = vi.hoisted(() => {
  let open = () => {};
  const promise = new Promise<void>((resolve) => {
    open = resolve;
  });
  return { promise, open: () => open() };
});
vi.mock("@/ui/dialog-surface", async (importOriginal) => {
  await gate.promise;
  return importOriginal();
});
vi.mock("@/core/commands", () => ({
  commands: {
    paletteQuery: vi.fn(async (_query, _scope, generation) => ({
      generation,
      rows: null,
    })),
    fsWarmIndex: vi.fn(async () => null),
  },
}));

it("switches the palette mode during the initial dialog import", async () => {
  vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  const [mode, setMode] = createSignal<"files" | "content">("files");
  const view = render(() => (
    <ShellPalette
      initialMode={mode()}
      actions={[]}
      root="/work"
      env={{ kind: "local" }}
      showHidden
      onOpenFile={vi.fn()}
      onDismiss={vi.fn()}
    />
  ));
  try {
    expect(screen.queryByRole("combobox")).toBeNull();
    setMode("content");
    expect(() => flush()).not.toThrow();
    gate.open();
    await vi.dynamicImportSettled();
    const input = await screen.findByRole<HTMLInputElement>("combobox");
    expect(input.value).toBe("#");
    await waitFor(() => expect(document.activeElement).toBe(input));
  } finally {
    view.unmount();
    gate.open();
  }
});
