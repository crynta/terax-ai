import { commands } from "@/core/commands";
import { commands as engine } from "@/core/settingsBindings";
import { ThemeProvider } from "@/features/theme/ThemeProvider";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { openUrl } from "@tauri-apps/plugin-opener";
import { flush } from "solid-js";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import Welcome from "../Welcome";

vi.mock("@/core/commands", () => ({
  commands: { settingsUpdate: vi.fn(async () => 1) },
}));
vi.mock("@/core/settingsBindings", () => ({
  commands: { settingsAgentSetup: vi.fn() },
}));
vi.mock("@/core/state", () => ({ useTopic: () => ({ value: {} }) }));
vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: vi.fn(async () => {}),
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

beforeAll(() => import("@/ui/dialog-surface"));
beforeEach(() => {
  cleanup();
  vi.stubGlobal("matchMedia", () => ({
    matches: false,
    addEventListener() {},
    removeEventListener() {},
  }));
  vi.clearAllMocks();
  vi.mocked(engine.settingsAgentSetup).mockImplementation(
    () => new Promise(() => {}),
  );
});
afterEach(() => vi.useRealTimers());

const show = async (kind: "new" | "updated") => {
  render(() => (
    <ThemeProvider>
      <Welcome
        kind={kind}
        activeTabId={1}
        palette={false}
        onClosed={() => {}}
      />
    </ThemeProvider>
  ));
  await screen.findByRole("dialog");
};
const press = (name: string | RegExp, role = "button") => {
  fireEvent.click(screen.getByRole(role, { name }));
  flush();
};
const tour = async (name: string | RegExp) => {
  await show("updated");
  press("Continue");
  await screen.findByRole("tab", { name: /Agents/ });
  press(name, "tab");
};

it("greets a new person and lets them choose the look", async () => {
  await show("new");
  expect(screen.getByRole("dialog", { name: "Welcome to Terax" })).toBeTruthy();
  fireEvent.click(screen.getByRole("radio", { name: "Dark" }));
  flush();
  expect(
    (screen.getByRole("radio", { name: "Dark" }) as HTMLInputElement).checked,
  ).toBe(true);
  expect(screen.queryByText("Solid 2")).toBeNull();
});

it("says after an update what 1.0 is built on", async () => {
  await show("updated");
  expect(screen.getByRole("dialog", { name: "Terax 1.0" })).toBeTruthy();
  expect(screen.getByText("Native libghostty")).toBeTruthy();
  expect(screen.queryByRole("radio")).toBeNull();
});

it("goes through the steps, back too, and is answered only at the end", async () => {
  await show("updated");
  press("Continue");
  expect(screen.getByRole("dialog", { name: "What's new" })).toBeTruthy();
  for (let part = 1; part < 6; part++) press("Continue");
  expect(
    screen.getByRole("tab", { name: /Keyboard/, selected: true }),
  ).toBeTruthy();
  press("Continue");
  expect(screen.getByRole("dialog", { name: "Set up agents" })).toBeTruthy();
  fireEvent.keyDown(document.activeElement as Element, { key: "ArrowLeft" });
  flush();
  expect(screen.getByRole("dialog", { name: "What's new" })).toBeTruthy();
  expect(commands.settingsUpdate).not.toHaveBeenCalled();
  press("Agents");
  press("Later");
  expect(screen.getByRole("dialog", { name: "You are all set" })).toBeTruthy();
  expect(commands.settingsUpdate).not.toHaveBeenCalled();
  press("Open Terax");
  expect(commands.settingsUpdate).toHaveBeenCalledWith(
    { welcome: "seen" },
    true,
  );
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("can be skipped at once", async () => {
  await show("new");
  press("Skip");
  expect(commands.settingsUpdate).toHaveBeenCalledOnce();
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("answers the worker's question and hears back", async () => {
  await tour("Orchestration");
  vi.useFakeTimers();
  expect(screen.getByText("Waiting")).toBeTruthy();
  press("Allow");
  expect(screen.queryByText("Waiting")).toBeNull();
  vi.advanceTimersByTime(3200);
  flush();
  expect(screen.getAllByText("Done")).toHaveLength(3);
  press("Again");
  expect(screen.getByText("Waiting")).toBeTruthy();
});

it("follows the agent into the next file, and stays where it is without", async () => {
  await show("updated");
  press("Continue");
  vi.useFakeTimers();
  press("Follow", "tab");
  const file = (name: RegExp) =>
    screen.getByRole("button", { name }).getAttribute("aria-pressed");
  vi.advanceTimersByTime(800);
  flush();
  expect(file(/total\.ts/)).toBe("true");
  press("Follow");
  vi.advanceTimersByTime(9000);
  flush();
  expect(file(/total\.ts/)).toBe("true");
  press("Follow");
  expect(file(/total\.test\.ts/)).toBe("true");
  press("Play again");
  expect(file(/total\.ts/)).toBe("true");
});

it("sends a comment and shows the changed line", async () => {
  await tour("Review");
  press("Comment");
  vi.useFakeTimers();
  press("Send");
  expect(screen.getByText("A new product has no rate yet")).toBeTruthy();
  vi.advanceTimersByTime(1800);
  flush();
  expect(screen.getByLabelText("Changed")).toBeTruthy();
  expect(document.querySelector("[data-fresh]")?.textContent).toContain("??");
});

it("lights a key up and keeps the window from acting on it", async () => {
  await tour("Keyboard");
  await waitFor(() => expect(screen.getByText("Review changes")).toBeTruthy());
  const outside = vi.fn();
  window.addEventListener("keydown", outside);
  const label = screen.getByText("Review changes").closest("li");
  const mac = label?.textContent?.includes("⌘");
  fireEvent.keyDown(
    document.activeElement as Element,
    mac
      ? { key: "r", code: "KeyR", metaKey: true, shiftKey: true }
      : { key: ",", code: "Comma", ctrlKey: true, shiftKey: true },
  );
  flush();
  window.removeEventListener("keydown", outside);
  expect(label?.dataset.pressed).toBe("");
  expect(outside).not.toHaveBeenCalled();
});

it("opens a session, and continues one from another app", async () => {
  await tour(/^Agents/);
  press(/Plan the migration/);
  expect(screen.getByText("Shall I begin?")).toBeTruthy();
  press("Continue here");
  expect(screen.queryByRole("button", { name: "Continue here" })).toBeNull();
});

it("takes a change from the commit to the merge", async () => {
  await tour("Git and GitHub");
  press("Commit");
  vi.useFakeTimers();
  press("Push 1");
  expect(screen.getByText("3 checks running")).toBeTruthy();
  vi.advanceTimersByTime(2000);
  flush();
  press("Merge");
  expect(screen.getByText("Merged")).toBeTruthy();
  press("Play again");
  expect(screen.getByRole("button", { name: "Commit" })).toBeTruthy();
});

it("ends with the places to find Terax", async () => {
  await show("new");
  press("Ready");
  press(/Star on GitHub/);
  press(/Changelog/);
  expect(vi.mocked(openUrl).mock.calls.flat()).toEqual([
    "https://github.com/crynta/terax-ai",
    "https://terax.app/changelog",
  ]);
});
