import { NewFileDialog } from "@/app/NewFileDialog";
import { commands } from "@/core/commands";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@/core/commands", () => ({
  commands: {
    fsCreateFile: vi.fn(async () => null),
    workspaceCommand: vi.fn(async () => null),
  },
}));
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("retries opening a newly created file without creating it again", async () => {
  vi.mocked(commands.workspaceCommand).mockRejectedValueOnce(
    "Workspace changed",
  );
  const dismiss = vi.fn();
  render(() => (
    <NewFileDialog
      root="/work"
      spaceId="a"
      env={{ kind: "local" }}
      dismiss={dismiss}
    />
  ));
  await vi.dynamicImportSettled();
  flush();
  const form = (await screen.findByRole("textbox")).closest("form");
  if (!form) throw new Error("New file form was not rendered");
  fireEvent.submit(form);
  await screen.findByText("Workspace changed");
  fireEvent.submit(form);
  await vi.waitFor(() => expect(dismiss).toHaveBeenCalledOnce());
  expect(commands.fsCreateFile).toHaveBeenCalledExactlyOnceWith(
    "/work/untitled.txt",
    { kind: "local" },
  );
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "openTab",
    spaceId: "a",
    activate: true,
    tab: { kind: "editor", path: "/work/untitled.txt", pin: true },
  });
});

it.each([
  ["C:\\", "notes.txt", "C:/notes.txt"],
  ["C:\\src", "D:\\notes.txt", "D:\\notes.txt"],
  ["C:\\src", "\\\\host\\share\\notes.txt", "\\\\host\\share\\notes.txt"],
])("creates the requested Windows path under %s", async (root, name, path) => {
  render(() => (
    <NewFileDialog
      root={root}
      spaceId="a"
      env={{ kind: "local" }}
      dismiss={vi.fn()}
    />
  ));
  fireEvent.input(await screen.findByRole("textbox"), {
    target: { value: name },
  });
  fireEvent.click(screen.getByRole("button", { name: "Create" }));
  await vi.waitFor(() =>
    expect(commands.fsCreateFile).toHaveBeenLastCalledWith(path, {
      kind: "local",
    }),
  );
});
