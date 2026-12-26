import type { Settings_Serialize } from "@/core/commands";
import { toast } from "@/ui/toast";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { SettingsProvider } from "../form";
import { ShortcutsSection } from "../ShortcutsSection";

vi.mock("@/ui/toast", () => ({ toast: { error: vi.fn() } }));

const ipc = vi.hoisted(() => ({ useTopic: vi.fn(), settingsUpdate: vi.fn() }));
vi.mock("@/core/state", () => ({ useTopic: ipc.useTopic }));
vi.mock("@/core/commands", () => ({
  commands: { settingsUpdate: ipc.settingsUpdate },
}));

beforeEach(() => {
  vi.resetAllMocks();
  ipc.settingsUpdate.mockResolvedValue(undefined);
});
afterEach(() => {
  cleanup();
});

function mount(shortcuts: Settings_Serialize["shortcuts"] = {}) {
  const [snapshot, setSnapshot] = createSignal({ shortcuts });
  ipc.useTopic.mockReturnValue({
    get value() {
      return snapshot();
    },
  });
  const view = render(() => (
    <SettingsProvider>
      <ShortcutsSection />
    </SettingsProvider>
  ));
  return { ...view, setSnapshot };
}

it("filters shortcut groups and captures modified keys after explicit activation", async () => {
  const view = mount({ "editor.save": [{ key: "q", ctrl: true }] });
  const search = view.getByRole("searchbox");
  fireEvent.input(search, { target: { value: "new tab" } });
  flush();
  expect(
    view.queryByRole("button", { name: /Change shortcut for Save file/ }),
  ).toBeNull();
  const record = view.getByRole("button", {
    name: /Change shortcut for New tab/,
  });
  fireEvent.click(record);
  flush();
  expect(record.getAttribute("aria-label")).toContain("Recording");
  expect(fireEvent.keyDown(record, { key: "Tab" })).toBe(true);
  fireEvent.keyDown(record, { key: "Shift", shiftKey: true });
  fireEvent.keyDown(record, { key: "z", shiftKey: true });
  fireEvent.keyDown(record, { key: "Escape" });
  flush();
  expect(ipc.settingsUpdate).not.toHaveBeenCalled();
  expect(record.getAttribute("aria-label")).toContain("Change shortcut");

  fireEvent.click(record);
  flush();
  fireEvent.keyDown(record, { key: "F6", ctrlKey: true, altKey: true });
  flush();
  expect(ipc.settingsUpdate).toHaveBeenCalledWith(
    {
      shortcuts: {
        "editor.save": [{ key: "q", ctrl: true }],
        "tab.new": [
          { key: "F6", ctrl: true, alt: true, meta: false, shift: false },
        ],
      },
    },
    null,
  );
  expect(record.getAttribute("aria-label")).not.toContain("F6");
  view.setSnapshot({
    shortcuts: { "tab.new": [{ key: "F6", ctrl: true, alt: true }] },
  });
  flush();
  expect(record.getAttribute("aria-label")).toContain("F6");
});

it("lists every binding of a shortcut", () => {
  const view = mount({
    "tab.new": [
      { key: "F5", ctrl: true },
      { key: "F6", alt: true },
    ],
  });
  const record = view.getByRole("button", {
    name: "Change shortcut for New tab (Ctrl F5 or Alt F6)",
  });
  for (const token of ["F5", "or", "F6"])
    expect(within(record).getByText(token)).toBeTruthy();
  const redo = view.getByRole("button", {
    name: /Change shortcut for Redo \(.+ or .+\)/,
  });
  expect(redo.querySelectorAll('[data-slot="kbd-group"]')).toHaveLength(2);

  view.setSnapshot({ shortcuts: { "tab.new": [] } });
  flush();
  expect(record.getAttribute("aria-label")).toContain("Unassigned");
  expect(within(record).queryByText("or")).toBeNull();
});

it("reports conflicts from Rust and retains the snapshot binding", async () => {
  ipc.settingsUpdate.mockRejectedValue({
    shortcuts: "tab.new[0] conflicts with editor.save",
  });
  const view = mount({ "tab.new": [{ key: "F5", ctrl: true }] });
  const record = view.getByRole("button", {
    name: /Change shortcut for New tab/,
  });
  fireEvent.click(record);
  flush();
  fireEvent.keyDown(record, { key: "s", ctrlKey: true });
  expect((await view.findByRole("alert")).textContent).toMatch(
    /^"Save.*" already uses these keys\.$/,
  );
  expect(toast.error).not.toHaveBeenCalled();
  expect(record.getAttribute("aria-label")).toContain("F5");
});

it("clears an override, restores one default, and resets all after confirmation", async () => {
  const view = mount({
    "tab.new": [{ key: "F5", ctrl: true }],
    "editor.save": [],
  });
  fireEvent.click(
    view.getByRole("button", { name: "Clear shortcut for New tab" }),
  );
  expect(ipc.settingsUpdate).toHaveBeenLastCalledWith(
    {
      shortcuts: { "tab.new": [], "editor.save": [] },
    },
    null,
  );
  flush();
  await vi.waitFor(() =>
    expect(
      view
        .getByRole("button", { name: "Reset shortcut for New tab" })
        .hasAttribute("disabled"),
    ).toBe(false),
  );
  fireEvent.click(
    view.getByRole("button", { name: "Reset shortcut for New tab" }),
  );
  expect(ipc.settingsUpdate).toHaveBeenLastCalledWith(
    { shortcuts: { "editor.save": [] } },
    null,
  );
  flush();
  const reset = view.getByRole("button", { name: "Reset all" });
  await vi.waitFor(() => expect(reset.hasAttribute("disabled")).toBe(false));
  fireEvent.click(reset);
  await vi.dynamicImportSettled();
  const dialog = await screen.findByRole("alertdialog", {
    name: "Reset all shortcuts?",
  });
  const cancel = within(dialog).getByRole("button", { name: "Cancel" });
  await vi.waitFor(() => expect(document.activeElement).toBe(cancel));
  const overlay = document.querySelector('[data-slot="alert-dialog-overlay"]');
  if (!overlay) throw new Error("Reset confirmation overlay was not rendered");
  fireEvent.pointerDown(overlay, { button: 0, pointerType: "mouse" });
  flush();
  expect(dialog.isConnected).toBe(true);
  fireEvent.keyDown(cancel, { key: "Escape" });
  await vi.waitFor(() => expect(dialog.isConnected).toBe(false));
  await vi.waitFor(() => expect(document.activeElement).toBe(reset));
  expect(ipc.settingsUpdate).toHaveBeenCalledTimes(2);
  fireEvent.click(reset);
  const reopened = await screen.findByRole("alertdialog", {
    name: "Reset all shortcuts?",
  });
  fireEvent.click(within(reopened).getByRole("button", { name: "Reset all" }));
  expect(ipc.settingsUpdate).toHaveBeenLastCalledWith({ shortcuts: {} }, null);
});
