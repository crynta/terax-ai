import { NewFileDialog } from "@/app/NewFileDialog";
import { commands } from "@/core/commands";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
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
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function () {
    this.open = false;
  };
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
