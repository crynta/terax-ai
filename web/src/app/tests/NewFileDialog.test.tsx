import { NewFileDialog } from "@/app/NewFileDialog";
import { commands } from "@/core/commands";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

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

beforeEach(() => {
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function () {
    this.open = false;
  };
});

it("retries opening a newly created file without creating it again", async () => {
  vi.mocked(commands.workspaceCommand).mockRejectedValueOnce(
    "Workspace changed",
  );
  const dismiss = vi.fn();
  const ui = render(() => (
    <NewFileDialog
      root="/work"
      spaceId="a"
      env={{ kind: "local" }}
      dismiss={dismiss}
    />
  ));
  const form = ui.container.querySelector("form");
  if (!form) throw new Error("New file form was not rendered");
  fireEvent.submit(form);
  await ui.findByText("Workspace changed");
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
  const ui = render(() => (
    <NewFileDialog
      root={root}
      spaceId="a"
      env={{ kind: "local" }}
      dismiss={vi.fn()}
    />
  ));
  fireEvent.input(ui.getByRole("textbox"), { target: { value: name } });
  fireEvent.click(ui.getByRole("button", { name: "Create" }));
  await vi.waitFor(() =>
    expect(commands.fsCreateFile).toHaveBeenLastCalledWith(path, {
      kind: "local",
    }),
  );
});
