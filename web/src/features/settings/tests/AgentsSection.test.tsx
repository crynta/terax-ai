import { commands } from "@/core/commands";
import { commands as library } from "@/core/settingsBindings";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { AgentsSection } from "../AgentsSection";
import { SettingsProvider } from "../form";

const legacy = vi.hoisted(() => ({
  listen: vi.fn(async (_event: string, _refresh: () => void) => () => {}),
}));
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
