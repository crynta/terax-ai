import { commands } from "@/core/commands";
import { commands as library } from "@/core/settingsBindings";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { AgentsSection } from "../AgentsSection";
import { SettingsProvider } from "../form";

const legacy = vi.hoisted(() => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("@tauri-apps/api/event", () => legacy);
vi.mock("@/core/commands", () => ({
  commands: {
    settingsUpdate: vi.fn(async () => 2),
  },
}));
vi.mock("@/core/settingsBindings", () => ({
  commands: { settingsAssistantLibrary: vi.fn(async () => null) },
}));
const initialSettings = { revision: 1, customInstructions: "Use pnpm" };
const [settings, setSettings] = createSignal(initialSettings);
vi.mock("@/core/state", () => ({
  useTopic: (name: string) => ({
    get value() {
      return name === "settings"
        ? settings()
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
          };
    },
  }),
}));
beforeEach(() => {
  setSettings(initialSettings);
  flush();
  vi.clearAllMocks();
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

it("saves the latest instructions once and preserves changes made during the write", async () => {
  const view = open();
  const field = view.getByRole<HTMLTextAreaElement>("textbox", {
    name: "Custom instructions",
  });
  const button = view.getByRole<HTMLButtonElement>("button", { name: "Save" });
  const update = vi.mocked(commands.settingsUpdate);
  let done!: () => void;
  const pending = new Promise<number>((resolve) => {
    done = () => resolve(2);
  });
  update.mockReturnValueOnce(pending).mockResolvedValueOnce(3);
  fireEvent.input(field, { target: { value: "Keep it short" } });
  fireEvent.click(button);
  fireEvent.click(button);
  flush();
  expect(update).toHaveBeenCalledExactlyOnceWith(
    { customInstructions: "Keep it short" },
    null,
  );
  expect(button.disabled).toBe(true);
  done();
  fireEvent.input(field, { target: { value: "Keep it shorter" } });
  await vi.waitFor(() => expect(button.disabled).toBe(false));
  setSettings({ revision: 2, customInstructions: "Keep it short" });
  flush();
  expect(field.value).toBe("Keep it shorter");
  fireEvent.click(button);
  flush();
  expect(button.disabled).toBe(true);
  expect(update).toHaveBeenLastCalledWith(
    { customInstructions: "Keep it shorter" },
    null,
  );
  await vi.waitFor(() => expect(button.disabled).toBe(false));
  expect(field.value).toBe("Keep it shorter");
  setSettings({ revision: 3, customInstructions: "Keep it shorter" });
  flush();
  setSettings({
    revision: 4,
    customInstructions: "Updated from another window",
  });
  flush();
  expect(field.isConnected).toBe(true);
  await vi.waitFor(() =>
    expect(field.value).toBe("Updated from another window"),
  );
});

it("keeps the custom instructions ready to retry when saving fails", async () => {
  const view = open();
  const field = view.getByLabelText<HTMLTextAreaElement>("Custom instructions");
  const save = view.getByRole<HTMLButtonElement>("button", { name: "Save" });
  const update = vi.mocked(commands.settingsUpdate);
  update.mockRejectedValueOnce(new Error("Write failed"));
  fireEvent.input(field, { target: { value: "Review the diff" } });
  fireEvent.click(save);
  flush();
  expect(save.disabled).toBe(true);
  await vi.waitFor(() => expect(save.disabled).toBe(false));
  expect(field.value).toBe("Review the diff");
  fireEvent.click(save);
  flush();
  await vi.waitFor(() => expect(save.disabled).toBe(false));
  expect(update.mock.calls).toEqual([
    [{ customInstructions: "Review the diff" }, null],
    [{ customInstructions: "Review the diff" }, null],
  ]);
});

async function editEntry(label: string, title: string) {
  const card = screen.getByText(label).closest(".group, li") as HTMLElement;
  fireEvent.click(within(card).getByTitle("Edit"));
  flush();
  await vi.dynamicImportSettled();
  return within(await screen.findByRole("dialog", { name: title }));
}

function delaySave() {
  let finish!: () => void;
  const pending = new Promise<null>((resolve) => {
    finish = () => resolve(null);
  });
  vi.mocked(library.settingsAssistantLibrary).mockReturnValueOnce(pending);
  return async () => {
    finish();
    await pending;
    flush();
  };
}

it("only offers profile edits and deletion on custom agents", async () => {
  const view = open();
  const builtin = within(
    view.getByText("Coder").closest(".group") as HTMLElement,
  );
  expect(builtin.queryByTitle("Edit")).toBeNull();
  expect(builtin.queryByTitle("Delete")).toBeNull();
  const custom = within(
    view.getByText("My reviewer").closest(".group") as HTMLElement,
  );
  fireEvent.click(custom.getByTitle("Delete"));
  expect(library.settingsAssistantLibrary).toHaveBeenCalledWith({
    kind: "deleteProfile",
    value: "my-reviewer",
  });
});

it("keeps all profile fields and the selected icon across batched edits", async () => {
  open();
  const dialog = await editEntry("My reviewer", "Edit agent");
  fireEvent.input(dialog.getByLabelText("Name"), { target: { value: "Docs" } });
  fireEvent.input(dialog.getByLabelText("Description"), {
    target: { value: "Read a draft" },
  });
  fireEvent.input(dialog.getByLabelText("Instructions"), {
    target: { value: "Check the links" },
  });
  fireEvent.click(dialog.getByRole("button", { name: "designer" }));
  flush();
  fireEvent.click(dialog.getByRole("button", { name: "Save" }));
  expect(library.settingsAssistantLibrary).toHaveBeenCalledWith({
    kind: "saveProfile",
    value: {
      id: "my-reviewer",
      name: "Docs",
      description: "Read a draft",
      instructions: "Check the links",
      icon: "designer",
      builtIn: false,
    },
  });
  await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

const entries = [
  ["My reviewer", "Edit agent", "saveProfile", "my-reviewer"],
  ["#explain", "Edit snippet", "saveSnippet", "saved"],
] as const;

it.each(entries)(
  "keeps edits made while saving %s",
  async (label, title, kind, id) => {
    open();
    const save = vi.mocked(library.settingsAssistantLibrary);
    await vi.waitFor(() => expect(save).toHaveBeenCalledWith(null));
    const dialog = await editEntry(label, title);
    const name = dialog.getByLabelText("Name") as HTMLInputElement;
    const button = dialog.getByRole("button", {
      name: "Save",
    }) as HTMLButtonElement;
    const finish = delaySave();
    fireEvent.input(name, { target: { value: "Before" } });
    fireEvent.click(button);
    fireEvent.click(button);
    flush();
    expect(button.disabled).toBe(true);
    expect(save.mock.calls.filter(([edit]) => edit?.kind === kind)).toEqual([
      [{ kind, value: expect.objectContaining({ id, name: "Before" }) }],
    ]);
    await Promise.resolve();
    // The edit can be queued in the same turn as a successful response.
    const completion = finish();
    fireEvent.input(name, { target: { value: "After" } });
    await completion;
    expect(screen.getByRole("dialog", { name: title })).toBeTruthy();
    expect(name.value).toBe("After");
    expect(button.disabled).toBe(false);
    fireEvent.click(button);
    expect(save).toHaveBeenLastCalledWith({
      kind,
      value: expect.objectContaining({ id, name: "After" }),
    });
    await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  },
);

it.each(entries)(
  "does not close a reopened editor for %s when an older save finishes",
  async (label, title) => {
    open();
    await vi.waitFor(() =>
      expect(library.settingsAssistantLibrary).toHaveBeenCalledWith(null),
    );
    const first = await editEntry(label, title);
    const finish = delaySave();
    fireEvent.click(first.getByRole("button", { name: "Save" }));
    flush();
    fireEvent.click(first.getByRole("button", { name: "Cancel" }));
    flush();
    await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const second = await editEntry(label, title);
    fireEvent.input(second.getByLabelText("Name"), {
      target: { value: "New draft" },
    });
    flush();
    await finish();
    const current = within(screen.getByRole("dialog", { name: title }));
    expect(current.getByDisplayValue("New draft")).toBeTruthy();
    fireEvent.click(current.getByRole("button", { name: "Cancel" }));
    flush();
  },
);

it("edits an existing profile in a draft and keeps Rust errors inside the dialog", async () => {
  const view = open();
  const card = view.getByText("My reviewer").closest(".group") as HTMLElement;
  fireEvent.click(within(card).getByTitle("Edit"));
  flush();
  await vi.dynamicImportSettled();
  const dialog = within(
    await screen.findByRole("dialog", { name: "Edit agent" }),
  );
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

  const retry = delaySave();
  fireEvent.click(dialog.getByRole("button", { name: "Save" }));
  flush();
  expect(dialog.queryByRole("alert")).toBeNull();
  expect(dialog.getByDisplayValue("Reviewer 2")).toBeTruthy();
  await retry();
  await vi.waitFor(() => expect(view.queryByRole("dialog")).toBeNull());
});

it("normalizes a snippet handle, rejects duplicates and sends the completed draft", async () => {
  const view = open();
  fireEvent.click(view.getByRole("button", { name: "New snippet" }));
  flush();
  await vi.dynamicImportSettled();
  const dialog = within(
    await screen.findByRole("dialog", { name: "New snippet" }),
  );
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
  await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});
