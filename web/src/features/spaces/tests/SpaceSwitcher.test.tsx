import {
  commands,
  type SpaceMeta_Serialize,
  type SpaceView_Serialize,
} from "@/core/commands";
import { SpaceSwitcher } from "@/features/spaces/SpaceSwitcher";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@solidjs/testing-library";
import { createSignal, flush, onCleanup } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const { opened, closed } = vi.hoisted(() => ({
  opened: vi.fn(),
  closed: vi.fn(),
}));
vi.mock("@/core/commands", () => ({
  commands: { workspaceCommand: vi.fn().mockResolvedValue(null) },
}));
vi.mock("@/core/state", () => ({
  useTopic(name: string) {
    opened(name);
    onCleanup(() => closed(name));
    return {
      get value() {
        return topics.get(name)?.();
      },
    };
  },
}));

const topics = new Map<string, () => SpaceView_Serialize | undefined>();
let afterHit: (() => void) | undefined;
afterEach(() => {
  afterHit?.();
  afterHit = undefined;
  cleanup();
  topics.clear();
  vi.clearAllMocks();
  vi.restoreAllMocks();
});

function space(id: string, name: string): SpaceMeta_Serialize {
  return {
    id,
    name,
    root: "/work",
    env: { kind: "local" },
    createdAt: null,
    updatedAt: null,
  };
}

const sample = [space("a", "First"), space("b", "Second")];

it("does not copy the private shell folder into a saved space", async () => {
  const [open, setOpen] = createSignal(false);
  const ui = render(() => (
    <SpaceSwitcher
      open={open()}
      onOpenChange={setOpen}
      spaces={sample}
      activeId="a"
      onClose={vi.fn()}
      activeView={{
        tabs: [
          {
            id: 2,
            kind: "terminal",
            private: true,
            cwd: "/private/location",
            cold: false,
            customTitle: null,
            blocks: false,
            title: "Private",
            activeLeafId: 2,
            tree: {
              kind: "leaf",
              id: 2,
              slotId: null,
              cwd: "/private/location",
            },
          },
        ],
        activeTabId: 2,
        tabMru: [2],
      }}
    />
  ));
  fireEvent.click(ui.getByTitle("Spaces"));
  flush();
  const dialog = within(await screen.findByRole("dialog", { name: "Spaces" }));
  fireEvent.click(dialog.getByRole("button", { name: "New space" }));
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith(
    expect.objectContaining({ kind: "createSpace", root: "/work" }),
  );
});

it("subscribes while open, dispatches create, rename, switch and close, and displays the topic update", async () => {
  const [open, setOpen] = createSignal(false);
  const [spaces, setSpaces] = createSignal(sample);
  const [active, setActive] = createSignal("a");
  const onClose = vi.fn();
  const ui = render(() => (
    <SpaceSwitcher
      open={open()}
      onOpenChange={setOpen}
      spaces={spaces()}
      activeId={active()}
      onClose={onClose}
    />
  ));
  expect(opened).not.toHaveBeenCalled();
  fireEvent.click(ui.getByTitle("Spaces"));
  flush();
  const dialog = within(await screen.findByRole("dialog", { name: "Spaces" }));
  expect(opened.mock.calls).toEqual([["space:a"], ["space:b"]]);
  fireEvent.click(dialog.getByRole("button", { name: "New space" }));
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "createSpace",
    name: "Space 3",
    root: "/work",
    env: { kind: "local" },
  });
  fireEvent.click(dialog.getAllByLabelText("Rename space")[1]);
  flush();
  const input = dialog.getByRole("textbox", {
    name: "Rename space",
  }) as HTMLInputElement;
  input.value = "Build";
  fireEvent.keyDown(input, { key: "Enter" });
  flush();
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "renameSpace",
    spaceId: "b",
    name: "Build",
  });
  setSpaces([sample[0], space("b", "Build")]);
  flush();
  fireEvent.click(dialog.getAllByLabelText("Delete space")[0]);
  expect(onClose).toHaveBeenCalledExactlyOnceWith({
    kind: "space",
    spaceId: "a",
  });
  fireEvent.click(dialog.getByRole("button", { name: "Build" }));
  flush();
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "switchSpace",
    spaceId: "b",
  });
  expect(closed.mock.calls.flat().sort()).toEqual(["space:a", "space:b"]);
  setActive("b");
  flush();
  expect(ui.getByTitle("Spaces").textContent).toBe("Build");
});

it("reorders spaces by the hovered edge and waits for the authoritative list", async () => {
  const [spaces, setSpaces] = createSignal(sample);
  render(() => (
    <SpaceSwitcher
      open
      onOpenChange={vi.fn()}
      spaces={spaces()}
      activeId="a"
      onClose={vi.fn()}
    />
  ));
  flush();
  const dialog = within(await screen.findByRole("dialog"));
  const source = dialog.getByRole("button", { name: "First" });
  const target = dialog.getByRole("button", { name: "Second" });
  Object.defineProperty(document, "elementFromPoint", {
    configurable: true,
    value: () => target,
  });
  afterHit = () => Reflect.deleteProperty(document, "elementFromPoint");
  vi.spyOn(
    target.closest("[data-drop]") as HTMLElement,
    "getBoundingClientRect",
  ).mockReturnValue(new DOMRect(0, 30, 200, 30));
  fireEvent.pointerDown(source, {
    pointerId: 1,
    button: 0,
    clientX: 20,
    clientY: 15,
  });
  fireEvent.pointerMove(source, { pointerId: 1, clientX: 20, clientY: 57 });
  fireEvent.pointerUp(source, { pointerId: 1 });
  flush();
  expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
    kind: "reorderSpaces",
    orderedIds: ["b", "a"],
  });
  expect(
    Array.from(screen.getByRole("dialog").querySelectorAll("[data-space-id]"))
      .map((row) => (row as HTMLElement).dataset.spaceId)
      .slice(0, 2),
  ).toEqual(["a", "a"]);
  setSpaces([sample[1], sample[0]]);
  flush();
  expect(
    screen
      .getByRole("dialog")
      .querySelector("[data-space-id]")
      ?.getAttribute("data-space-id"),
  ).toBe("b");
});

it("renders inactive topic tabs on expansion and dispatches cross-space drops", async () => {
  const [view, setView] = createSignal<SpaceView_Serialize>();
  topics.set("space:b", view);
  render(() => (
    <SpaceSwitcher
      open
      activeId="a"
      spaces={sample}
      onOpenChange={vi.fn()}
      onClose={vi.fn()}
    />
  ));
  flush();
  const dialog = within(await screen.findByRole("dialog"));
  fireEvent.click(dialog.getByLabelText("Expand"));
  flush();
  setView({
    activeTabId: null,
    tabMru: [],
    tabs: [
      {
        id: 3,
        cold: true,
        title: "Preview",
        kind: "preview",
        url: "https://example.org",
      },
    ],
  });
  flush();
  const tab = dialog.getByRole("button", { name: "Preview" });
  const first = dialog.getByRole("button", { name: "First" });
  Object.defineProperty(document, "elementFromPoint", {
    configurable: true,
    value: () => first,
  });
  afterHit = () => Reflect.deleteProperty(document, "elementFromPoint");
  fireEvent.pointerDown(tab, {
    pointerId: 1,
    button: 0,
    clientX: 20,
    clientY: 60,
  });
  fireEvent.pointerMove(tab, { pointerId: 1, clientX: 20, clientY: 10 });
  fireEvent.pointerUp(tab, { pointerId: 1 });
  expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
    kind: "moveTab",
    tabId: 3,
    targetSpaceId: "a",
  });
});

it("starts on the open space, moves with the arrows and gives the keyboard back", async () => {
  const [open, setOpen] = createSignal(false);
  const ui = render(() => (
    <>
      <button type="button">Terminal</button>
      <SpaceSwitcher
        open={open()}
        onOpenChange={setOpen}
        spaces={sample}
        activeId="b"
        onClose={vi.fn()}
      />
    </>
  ));
  const terminal = ui.getByRole("button", { name: "Terminal" });
  terminal.focus();
  setOpen(true);
  flush();
  const dialog = within(await screen.findByRole("dialog", { name: "Spaces" }));
  const spot = (name: string) => dialog.getByRole("button", { name });
  expect(document.activeElement).toBe(spot("Second"));
  fireEvent.keyDown(spot("Second"), { key: "ArrowUp" });
  expect(document.activeElement).toBe(spot("First"));
  expect(dialog.getAllByRole("button", { name: "Expand" })).toHaveLength(1);
  fireEvent.keyDown(spot("First"), { key: "ArrowRight" });
  flush();
  expect(dialog.queryByRole("button", { name: "Expand" })).toBeNull();
  fireEvent.keyDown(spot("First"), { key: "End" });
  expect(document.activeElement).toBe(spot("New space"));
  setOpen(false);
  flush();
  await vi.waitFor(() => expect(document.activeElement).toBe(terminal));
});
