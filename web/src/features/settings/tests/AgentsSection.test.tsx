import { commands } from "@/core/commands";
import { commands as library } from "@/core/settingsBindings";
import { cleanup, fireEvent, render, within } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { AgentsSection } from "../AgentsSection";
import { SettingsProvider } from "../form";

const legacy = vi.hoisted(() => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("@tauri-apps/api/event", () => legacy);
vi.mock("@/core/commands", () => ({
  commands: {
    settingsUpdate: vi.fn(async () => null),
  },
}));
vi.mock("@/core/settingsBindings", () => ({
  commands: { settingsAssistantLibrary: vi.fn(async () => null) },
}));
vi.mock("@/core/state", () => ({
  useTopic: (name: string) => ({
    value:
      name === "settings"
        ? { customInstructions: "Use pnpm" }
        : {
            profiles: [
              {
                id: "my-reviewer",
                name: "My reviewer",
                description: "Checks files",
                instructions: "Review",
                icon: "reviewer",
                builtIn: false,
              },
            ],
            activeId: "my-reviewer",
            snippets: [
              {
                id: "saved",
                name: "Explain",
                handle: "explain",
                description: "",
                content: "Explain this",
              },
            ],
          },
  }),
}));
beforeEach(() => {
  vi.clearAllMocks();
  Object.defineProperties(HTMLDialogElement.prototype, {
    showModal: {
      configurable: true,
      value(this: HTMLDialogElement) {
        this.setAttribute("open", "");
      },
    },
    close: {
      configurable: true,
      value(this: HTMLDialogElement) {
        this.removeAttribute("open");
      },
    },
  });
});
afterEach(cleanup);
function open() {
  return render(() => (
    <SettingsProvider>
      <AgentsSection />
    </SettingsProvider>
  ));
}

it("reads the native library, changes a profile, and saves empty custom instructions", async () => {
  const view = open();
  await vi.waitFor(() =>
    expect(library.settingsAssistantLibrary).toHaveBeenCalledWith(null),
  );
  const card = view.getByText("My reviewer").closest(".group") as HTMLElement;
  expect(within(card).getByRole("button", { name: "Active" })).toBeTruthy();
  fireEvent.click(
    within(view.getByText("Coder").closest(".group") as HTMLElement).getByRole(
      "button",
      { name: "Use agent" },
    ),
  );
  expect(library.settingsAssistantLibrary).toHaveBeenCalledWith({
    kind: "selectProfile",
    value: "builtin:coder",
  });
  const instructions = view.getByRole("textbox", {
    name: "Custom instructions",
  });
  fireEvent.input(instructions, { target: { value: "" } });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Save" }));
  flush();
  expect(commands.settingsUpdate).toHaveBeenCalledWith(
    { customInstructions: "" },
    null,
  );
});

it("edits an existing profile in a draft and keeps Rust errors inside the dialog", async () => {
  const view = open();
  const card = view.getByText("My reviewer").closest(".group") as HTMLElement;
  fireEvent.click(within(card).getByTitle("Edit"));
  flush();
  const dialog = within(view.getByRole("dialog", { name: "Edit agent" }));
  fireEvent.input(dialog.getByLabelText("Name"), {
    target: { value: "Reviewer 2" },
  });
  flush();
  vi.mocked(library.settingsAssistantLibrary).mockRejectedValueOnce(
    "Write failed",
  );
  fireEvent.click(dialog.getByRole("button", { name: "Save" }));
  expect((await dialog.findByRole("alert")).textContent).toBe("Write failed");
  expect(library.settingsAssistantLibrary).toHaveBeenCalledWith({
    kind: "saveProfile",
    value: expect.objectContaining({ id: "my-reviewer", name: "Reviewer 2" }),
  });
  expect(view.getByText("My reviewer")).toBeTruthy();
});

it("normalizes a snippet handle, rejects duplicates and sends the completed draft", async () => {
  const view = open();
  fireEvent.click(view.getByRole("button", { name: "New snippet" }));
  flush();
  const dialog = within(view.getByRole("dialog", { name: "New snippet" }));
  for (const [label, value] of [
    ["Name", "A review"],
    ["Content", "Check changes"],
    ["Handle", "EXPLAIN"],
  ]) {
    fireEvent.input(dialog.getByLabelText(label), { target: { value } });
    flush();
  }
  expect(dialog.getByText("Already in use.")).toBeTruthy();
  expect(
    (dialog.getByRole("button", { name: "Save" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  fireEvent.input(dialog.getByLabelText("Handle"), {
    target: { value: "Code review" },
  });
  flush();
  fireEvent.click(dialog.getByRole("button", { name: "Save" }));
  expect(library.settingsAssistantLibrary).toHaveBeenCalledWith({
    kind: "saveSnippet",
    value: expect.objectContaining({
      handle: "code-review",
      content: "Check changes",
    }),
  });
  await vi.waitFor(() => expect(view.queryByRole("dialog")).toBeNull());
});
