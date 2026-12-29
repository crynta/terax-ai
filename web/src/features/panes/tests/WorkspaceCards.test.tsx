import { commands, type WorkspaceLayout } from "@/core/commands";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createRoot, createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { CardHeaders, createCardLayout, projectCards } from "../WorkspaceCards";

vi.mock("@/core/commands", () => ({
  commands: { workspaceCommand: vi.fn(async () => null) },
}));
vi.mock("@/app/close", () => ({ reportError: vi.fn() }));
afterEach(cleanup);
const card = (activeTabId: number) => ({
  kind: "card" as const,
  activeTabId,
  tabs: [activeTabId],
});
const layout: WorkspaceLayout = {
  kind: "split",
  id: 12,
  dir: "row",
  ratios: [0.6, 0.4],
  children: [
    card(1),
    {
      kind: "split",
      id: 13,
      dir: "col",
      ratios: [0.25, 0.75],
      children: [card(2), card(3)],
    },
  ],
};

it("keeps every divider inside its parent and ignores obsolete resize previews", () => {
  const saved = projectCards(layout);
  expect(saved.rects.get(3)).toEqual({
    left: 60,
    top: 25,
    width: 40,
    height: 75,
  });
  expect(saved.dividers[1].line).toEqual({
    left: 60,
    top: 25,
    width: 40,
    height: 0,
  });
  const live = projectCards(layout, { id: 13, ratios: [0.35, 0.65] });
  expect(live.rects.get(3)).toEqual({
    left: 60,
    top: 35,
    width: 40,
    height: 65,
  });
  expect(projectCards(layout, { id: 13, ratios: [1] })).toEqual(saved);
});

it("resizes only the addressed split by keyboard and restores the same maximize control", () => {
  const view = render(() => {
    const model = createCardLayout(
      () => layout,
      () => 3,
    );
    return (
      <CardHeaders
        model={model}
        active={3}
        focus={() => {}}
        render={(c) => <span>{c().activeTabId}</span>}
      />
    );
  });
  const row = view.getByRole("separator", { name: "Resize rows" });
  fireEvent.keyDown(row, { key: "ArrowRight" });
  expect(commands.workspaceCommand).not.toHaveBeenCalled();
  fireEvent.keyDown(row, { key: "ArrowDown" });
  expect(commands.workspaceCommand).toHaveBeenCalledWith({
    kind: "resizeCards",
    tabId: 3,
    splitId: 13,
    ratios: [0.3, 0.7],
  });
  const zoom = view.getAllByRole("button", { name: "Maximize pane" })[2];
  zoom.focus();
  fireEvent.click(zoom);
  flush();
  expect(view.queryByRole("separator")).toBeNull();
  expect(view.getByRole("button", { name: "Restore panes" })).toBe(zoom);
  expect(document.activeElement).toBe(zoom);
  fireEvent.click(zoom);
  flush();
  expect(view.getAllByRole("separator")).toHaveLength(2);
});

it("ends a running split at once when a card is maximized", () => {
  const cancel = vi.fn();
  const animate = vi.fn(() => ({ cancel }) as unknown as Animation);
  const before = HTMLElement.prototype.animate;
  HTMLElement.prototype.animate = animate;
  const [layout, setLayout] = createSignal<WorkspaceLayout>(card(1));
  const view = render(() => (
    <CardHeaders
      model={createCardLayout(layout, () => 1)}
      active={1}
      focus={() => {}}
      render={(c) => <span>{c().activeTabId}</span>}
    />
  ));
  setLayout({
    kind: "split",
    id: 9,
    dir: "row",
    children: [card(1), card(2)],
    ratios: [0.5, 0.5],
  });
  flush();
  expect(animate).toHaveBeenCalledTimes(2);
  expect(cancel).not.toHaveBeenCalled();
  fireEvent.click(view.getAllByRole("button", { name: "Maximize pane" })[0]);
  flush();
  expect(cancel).toHaveBeenCalledTimes(2);
  HTMLElement.prototype.animate = before;
});

it("shows every card again after a tab leaves the maximized one", () => {
  const many = (activeTabId: number, ...tabs: number[]) => ({
    kind: "card" as const,
    activeTabId,
    tabs,
  });
  const split = (...children: WorkspaceLayout[]): WorkspaceLayout => ({
    kind: "split",
    id: 12,
    dir: "row",
    ratios: children.map(() => 1 / children.length),
    children,
  });
  const [tree, setTree] = createSignal(split(many(1, 1, 2), many(3, 3)));
  let model!: ReturnType<typeof createCardLayout>;
  const dispose = createRoot((end) => {
    model = createCardLayout(tree, () => 1);
    return end;
  });
  model.setMax(1);
  flush();
  expect(model.zoomed()).toBeTruthy();
  // Another card changes, or a tab closes: still maximized.
  setTree(split(many(1, 1, 2), many(3, 3), many(4, 4)));
  flush();
  expect(model.zoomed()).toBeTruthy();
  setTree(split(many(2, 2), many(1, 1), many(3, 3)));
  flush();
  expect(model.zoomed()).toBeUndefined();
  expect([1, 2, 3].every(model.shown)).toBe(true);
  dispose();
});

it("stays maximized when one of its tabs closes, until it is the only card", () => {
  const card = (activeTabId: number, ...tabs: number[]) => ({
    kind: "card" as const,
    activeTabId,
    tabs,
  });
  const split = (...children: WorkspaceLayout[]): WorkspaceLayout => ({
    kind: "split",
    id: 12,
    dir: "row",
    ratios: children.map(() => 1 / children.length),
    children,
  });
  const [tree, setTree] = createSignal<WorkspaceLayout>(
    split(card(1, 1, 2, 5), card(3, 3)),
  );
  const [active, setActive] = createSignal(1);
  let model!: ReturnType<typeof createCardLayout>;
  const dispose = createRoot((end) => {
    model = createCardLayout(tree, active);
    return end;
  });
  model.setMax(1);
  flush();
  // The tab it was maximized with closes in the background, then the selected one.
  setActive(2);
  flush();
  setTree(split(card(2, 2, 5), card(3, 3)));
  flush();
  expect(model.zoomed()).toBeTruthy();
  setTree(split(card(5, 5), card(3, 3)));
  setActive(5);
  flush();
  expect(model.zoomed()).toBeTruthy();
  setTree(card(5, 5));
  flush();
  setTree(split(card(5, 5), card(6, 6)));
  flush();
  expect(model.zoomed()).toBeUndefined();
  dispose();
});
