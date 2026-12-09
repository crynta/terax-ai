import { toast } from "@/ui/toast";
import type { Settings_Serialize } from "@/core/commands";
import { cleanup, fireEvent, render, within } from "@solidjs/testing-library";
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
  vi.resetAllMocks();
  ipc.settingsUpdate.mockResolvedValue(undefined);
});
afterEach(() => {
  cleanup();
  Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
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
  await vi.waitFor(() =>
    expect(toast.error).toHaveBeenCalledWith(
      "shortcuts: tab.new[0] conflicts with editor.save",
    ),
  );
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
  const reset = view.getByRole("button", { name: "Reset All" });
  await vi.waitFor(() => expect(reset.hasAttribute("disabled")).toBe(false));
  fireEvent.click(reset);
  const dialog = view.getByRole("dialog", { name: "Reset all shortcuts?" });
  fireEvent.click(view.getByRole("button", { name: "Cancel" }));
  expect(dialog.hasAttribute("open")).toBe(false);
  expect(ipc.settingsUpdate).toHaveBeenCalledTimes(2);
  fireEvent.click(reset);
  fireEvent.click(within(dialog).getByRole("button", { name: "Reset All" }));
  expect(ipc.settingsUpdate).toHaveBeenLastCalledWith({ shortcuts: {} }, null);
});
