import { Header } from "@/features/header/Header";
import { NotificationBell } from "@/features/header/NotificationBell";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({
  agentHooksStatus: vi.fn().mockResolvedValue(false),
}));

const topics = vi.hoisted(() => ({}) as Record<string, unknown>);
vi.mock("@/core/commands", () => ({ commands: native }));
vi.mock("@/core/state", () => ({
  useTopic: (name: string) => ({
    get value() {
      return topics[name];
    },
  }),
}));
vi.mock("@/core/platform", () => ({
  IS_MAC: true,
  USE_CUSTOM_WINDOW_CONTROLS: false,
}));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("dispatches toolbar actions and manages compact search focus and navigation", async () => {
  const onToggleSidebar = vi.fn();
  const onOpenCommandPalette = vi.fn();
  const onOpenSettings = vi.fn();
  const registerSearchFocus = vi.fn();
  const searchTarget = {
    kind: "terminal" as const,
    setQuery: vi.fn(),
    clearQuery: vi.fn(),
    findNext: vi.fn(),
    findPrevious: vi.fn(),
    focus: vi.fn(),
  };
  let observerCallback: ResizeObserverCallback | undefined;
  const disconnect = vi.fn();
  class Observer {
    constructor(callback: ResizeObserverCallback) {
      observerCallback = callback;
    }
    observe = vi.fn();
    unobserve = vi.fn();

    disconnect = disconnect;
  }
  vi.stubGlobal("ResizeObserver", Observer);

  const view = render(() => (
    <Header
      onToggleSidebar={onToggleSidebar}
      onOpenCommandPalette={onOpenCommandPalette}
      onOpenSettings={onOpenSettings}
      bell={{ count: 0, onLand: vi.fn(), onOpenTab: vi.fn() }}
      renderTabs={(compact) => (
        <span>{compact() ? "Compact tabs" : "Tabs"}</span>
      )}
      searchTarget={searchTarget}
      registerSearchFocus={registerSearchFocus}
    />
  ));
  view.getByRole("button", { name: "Toggle sidebar" }).click();
  view.getByRole("button", { name: "Command palette" }).click();
  view.getByRole("button", { name: "Settings" }).click();
  expect(onToggleSidebar).toHaveBeenCalledOnce();
  expect(onOpenCommandPalette).toHaveBeenCalledOnce();
  expect(onOpenSettings).toHaveBeenCalledOnce();

  expect(view.getByText("Tabs")).toBeDefined();
  observerCallback?.(
    [{ contentRect: { width: 600 } } as ResizeObserverEntry],
    new Observer(vi.fn()),
  );
  flush();
  expect(view.getByText("Compact tabs")).toBeDefined();
  expect(view.queryByRole("textbox")).toBeNull();

  view.getByRole("button", { name: "Search" }).click();
  flush();
  const field = view.getByRole("textbox", { name: "Search" });
  await waitFor(() => expect(document.activeElement).toBe(field));
  fireEvent.input(field, { target: { value: "git" } });
  flush();
  expect(searchTarget.setQuery).toHaveBeenCalledWith("git");
  fireEvent.keyDown(field, { key: "Enter" });
  fireEvent.keyDown(field, { key: "Enter", shiftKey: true });
  expect(searchTarget.findNext).toHaveBeenCalledWith("git");
  expect(searchTarget.findPrevious).toHaveBeenCalledWith("git");
  fireEvent.keyDown(field, { key: "Escape" });
  flush();
  expect(searchTarget.clearQuery).toHaveBeenCalledOnce();
  expect(searchTarget.focus).toHaveBeenCalledOnce();
  expect(view.queryByRole("textbox")).toBeNull();
  expect(registerSearchFocus).toHaveBeenCalledWith(expect.any(Function));
  view.unmount();
  expect(registerSearchFocus).toHaveBeenLastCalledWith(undefined);
  expect(disconnect).toHaveBeenCalledOnce();
});

it("shows the engine's number and opens the list by click or shortcut", async () => {
  topics.attention = {
    lines: [],
    working: [],
    quiet: [],
    unchecked: [],
    needsCount: 0,
  };
  const [count, setCount] = createSignal(11);
  let jump: (() => void) | undefined;
  const view = render(() => (
    <Header
      onToggleSidebar={vi.fn()}
      onOpenCommandPalette={vi.fn()}
      onOpenSettings={vi.fn()}
      renderTabs={() => null}
      bell={{
        count: count(),
        onLand: vi.fn(),
        onOpenTab: vi.fn(),
        register: (next) => {
          jump = next;
        },
      }}
    />
  ));
  expect(view.getByText("11")).toBeDefined();
  const bell = view.getByRole("button", { name: "For you, 11 waiting" });
  setCount(0);
  flush();
  expect(view.queryByText("11")).toBeNull();
  bell.click();
  flush();
  expect(await screen.findByText("Nothing needs you in Terax")).toBeDefined();
  bell.click();
  flush();
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  jump?.();
  flush();
  const list = await screen.findByRole("region", { name: "For you" });
  await waitFor(() => expect(document.activeElement).toBe(list));
  view.unmount();
  expect(jump).toBeUndefined();
});

const task = (key: string, patch: Record<string, unknown> = {}) => ({
  id: key,
  subject: key,
  projectRoot: "/work/app",
  group: "new",
  kind: "finished",
  version: 1,
  at: Date.now(),
  text: "All checks pass.",
  says: "provider",
  clauses: [],
  target: { kind: "agent", agent: key },
  tabId: null,
  sinceSeen: 1,
  muted: false,
  ...patch,
});
function bell(lines: unknown[]) {
  const [attention, setAttention] = createSignal<Record<string, unknown>>({
    seq: 1,
    awaySince: null,
    needsCount: 0,
    lines,
    working: [],
    quiet: [],
    unchecked: [],
  });
  Object.defineProperty(topics, "attention", {
    configurable: true,
    get: attention,
  });
  let jump: ((session?: string) => void) | undefined;
  const onOpenFolder = vi.fn();
  render(() => (
    <NotificationBell
      count={0}
      activeTabId={1}
      onLand={vi.fn()}
      onOpenTab={vi.fn()}
      onOpenFolder={onOpenFolder}
      register={(next) => {
        jump = next;
      }}
    />
  ));
  flush();
  return {
    onOpenFolder,
    jump: (session?: string) => {
      jump?.(session);
      flush();
    },
    set(patch: Record<string, unknown>) {
      setAttention((old) => ({ ...old, ...patch }));
      flush();
    },
  };
}

it("marks the bell when something is new, but not for the answer on screen", () => {
  const { set } = bell([task("a", { tabId: 1 })]);
  expect(screen.getByRole("button", { name: "For you" })).toBeDefined();
  set({ lines: [task("a", { tabId: 1 }), task("b", { tabId: 2 })] });
  expect(
    screen.getByRole("button", { name: "For you, something new" }),
  ).toBeDefined();
});

it("goes to what one session asks, also when the card is already open", async () => {
  const needs = { group: "needs", kind: "question", text: "Which one?" };
  const worker = (id: string) => ({
    id,
    kind: "codex",
    name: id,
    parent: null,
    cwd: "/work/app",
    surface: { kind: "headless" },
    observed: { kind: "live" },
    phase: "needsInput",
  });
  topics["orchestration:agents"] = { one: worker("one"), two: worker("two") };
  const { jump } = bell([task("one", needs), task("two", needs)]);
  const focused = () =>
    document.activeElement?.closest("[data-line]")?.getAttribute("data-line");
  jump("two");
  await waitFor(() => expect(focused()).toBe("two"));
  jump("one");
  expect(focused()).toBe("one");
});

it.each([
  [4, true, false],
  [60, false, false],
  [60, true, true],
])(
  "says what happened while away once, after %s minutes with news %s",
  async (minutes, news, shown) => {
    const { jump, set } = bell([]);
    const since = Date.now() - minutes * 6e4;
    set({ awaySince: since });
    set({ awaySince: null, lines: news ? [task("a")] : [] });
    const heading = () =>
      screen.queryByRole("heading", { name: /While you were away/ });
    expect(heading()).toBeNull();
    jump();
    await screen.findByRole("region", { name: "For you" });
    expect(heading()?.textContent).toBe(
      shown ? "While you were away 1h" : undefined,
    );
    const button = screen.getByRole("button", { name: /^For you/ });
    button.click();
    flush();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    button.click();
    flush();
    await screen.findByRole("region", { name: "For you" });
    expect(heading()).toBeNull();
  },
);
