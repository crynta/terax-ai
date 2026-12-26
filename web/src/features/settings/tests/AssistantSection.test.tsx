import { commands } from "@/core/commands";
import { commands as library } from "@/core/settingsBindings";
import { toast } from "@/ui/toast";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@solidjs/testing-library";
import { createSignal, flush, Show } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { AssistantSection } from "../AssistantSection";
import { SettingsProvider } from "../form";

const legacy = vi.hoisted(() => ({
  listen: vi.fn(async (_event: string, _refresh: () => void) => () => {}),
}));
vi.mock("@tauri-apps/api/event", () => legacy);
vi.mock("@/ui/toast", () => ({ toast: { error: vi.fn() } }));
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
      <AssistantSection />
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
      { name: "Use" },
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
  const update = vi.mocked(commands.settingsUpdate);
  let done!: () => void;
  const pending = new Promise<number>((resolve) => {
    done = () => resolve(2);
  });
  update.mockReturnValueOnce(pending).mockResolvedValueOnce(3);
  fireEvent.input(field, { target: { value: "First draft" } });
  flush();
  const button = view.getByRole<HTMLButtonElement>("button", { name: "Save" });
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
  const update = vi.mocked(commands.settingsUpdate);
  update.mockRejectedValueOnce(new Error("Write failed"));
  fireEvent.input(field, { target: { value: "First draft" } });
  flush();
  const save = view.getByRole<HTMLButtonElement>("button", { name: "Save" });
  fireEvent.input(field, { target: { value: "Review the diff" } });
  fireEvent.click(save);
  flush();
  expect(save.disabled).toBe(true);
  await vi.waitFor(() => expect(save.disabled).toBe(false));
  expect(field.value).toBe("Review the diff");
  expect(view.getByRole("alert").textContent).toContain("Write failed");
  fireEvent.click(save);
  flush();
  await vi.waitFor(() => expect(save.disabled).toBe(false));
  expect(update.mock.calls).toEqual([
    [{ customInstructions: "Review the diff" }, null],
    [{ customInstructions: "Review the diff" }, null],
  ]);
});

it("leaves a failed draft's error behind when reopening the page", async () => {
  const [visible, setVisible] = createSignal(true);
  const view = render(() => (
    <SettingsProvider>
      <Show when={visible()}>
        <AssistantSection />
      </Show>
    </SettingsProvider>
  ));
  vi.mocked(commands.settingsUpdate).mockRejectedValueOnce("Save failed");
  fireEvent.input(view.getByLabelText("Custom instructions"), {
    target: { value: "A draft" },
  });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Save" }));
  await view.findByRole("alert");
  setVisible(false);
  flush();
  setVisible(true);
  flush();
  expect(view.getByDisplayValue("Use pnpm")).toBeTruthy();
  expect(view.queryByRole("alert")).toBeNull();
});

it("reports an unsuccessful save even if the section has closed", async () => {
  const view = open();
  let fail!: (reason: Error) => void;
  vi.mocked(commands.settingsUpdate).mockReturnValueOnce(
    new Promise((_, reject) => {
      fail = reject;
    }),
  );
  fireEvent.input(view.getByLabelText("Custom instructions"), {
    target: { value: "A draft" },
  });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Save" }));
  view.unmount();
  fail(new Error("Cannot save"));
  await vi.waitFor(() =>
    expect(toast.error).toHaveBeenCalledExactlyOnceWith("Cannot save"),
  );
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
  const dialog = await editEntry("My reviewer", "Edit persona");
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
  ["My reviewer", "Edit persona", "saveProfile", "my-reviewer"],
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
    await screen.findByRole("dialog", { name: "Edit persona" }),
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

it.each(["-", " "])(
  "keeps a typed %j separator in the snippet handle",
  async (separator) => {
    const view = open();
    fireEvent.click(view.getByRole("button", { name: "New snippet" }));
    flush();
    await vi.dynamicImportSettled();
    const dialog = within(
      await screen.findByRole("dialog", { name: "New snippet" }),
    );
    const handle = dialog.getByLabelText("Handle") as HTMLInputElement;
    for (const key of `Code${separator}review`) {
      fireEvent.input(handle, { target: { value: handle.value + key } });
      flush();
    }
    fireEvent.blur(handle);
    flush();
    expect(handle.value).toBe("code-review");
    fireEvent.input(dialog.getByLabelText("Name"), {
      target: { value: "Review" },
    });
    fireEvent.input(dialog.getByLabelText("Content"), {
      target: { value: "Review the code" },
    });
    flush();
    await vi.waitFor(() =>
      expect(library.settingsAssistantLibrary).toHaveBeenCalledWith(null),
    );
    vi.mocked(library.settingsAssistantLibrary).mockRejectedValueOnce(
      "Save failed",
    );
    const save = dialog.getByRole("button", { name: "Save" });
    fireEvent.click(save);
    await dialog.findByRole("alert");
    expect(handle.value).toBe("code-review");
    fireEvent.click(save);
    await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const attempts = vi
      .mocked(library.settingsAssistantLibrary)
      .mock.calls.filter(([edit]) => edit?.kind === "saveSnippet");
    expect(attempts).toHaveLength(2);
    expect(attempts[1]).toEqual(attempts[0]);
    expect(attempts[1][0]).toMatchObject({
      value: { handle: "code-review", content: "Review the code" },
    });
  },
);

it("prefills an existing handle and keeps its identity on save", async () => {
  const view = open();
  const row = view.getByText("#explain").closest("li");
  if (!row) throw new Error("Missing snippet row");
  fireEvent.click(within(row).getByTitle("Edit"));
  flush();
  await vi.dynamicImportSettled();
  const dialog = within(
    await screen.findByRole("dialog", { name: "Edit snippet" }),
  );
  const handle = dialog.getByLabelText("Handle") as HTMLInputElement;
  expect(handle.value).toBe("explain");
  fireEvent.input(handle, { target: { value: "  Explain  MORE!! " } });
  fireEvent.blur(handle);
  flush();
  expect(handle.value).toBe("explain-more");
  fireEvent.click(dialog.getByRole("button", { name: "Save" }));
  expect(library.settingsAssistantLibrary).toHaveBeenCalledWith({
    kind: "saveSnippet",
    value: expect.objectContaining({
      id: "saved",
      handle: "explain-more",
      content: "Explain this",
    }),
  });
  await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

it("refreshes the snippet library on another window's edit until unmounted", async () => {
  const view = open();
  const load = vi.mocked(library.settingsAssistantLibrary);
  await vi.waitFor(() => expect(load).toHaveBeenCalledExactlyOnceWith(null));
  const refresh = legacy.listen.mock.calls.find(
    ([event]) => event === "terax://ai-snippets-changed",
  )?.[1];
  if (!refresh) throw new Error("Missing snippet listener");
  refresh();
  expect(load).toHaveBeenCalledTimes(2);
  expect(load).toHaveBeenLastCalledWith(null);
  view.unmount();
  refresh();
  expect(load).toHaveBeenCalledTimes(2);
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
