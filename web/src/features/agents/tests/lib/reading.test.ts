import { watchReading } from "@/features/agents/lib/reading";
import { fireEvent } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({ attentionSeen: vi.fn() }));
vi.mock("@/core/commands", () => ({ commands: native }));

const line = {
  id: "claude:a",
  group: "new",
  version: 3,
  target: { kind: "pane", tabId: 1, leafId: 5, ptyId: 9 },
};
let atEnd = true;
let stop = () => {};
const pane = () => document.querySelector("#in") as HTMLElement;

beforeEach(() => {
  native.attentionSeen.mockReset().mockResolvedValue(null);
  atEnd = true;
  vi.stubGlobal("requestAnimationFrame", (run: () => void) => {
    run();
    return 0;
  });
  document.body.innerHTML = `<button id="out"></button><div data-active-panel="true">
    <div data-pane-leaf="5"><textarea id="in"></textarea></div>
    <div data-pane-leaf="6"><textarea id="beside"></textarea></div></div>`;
  stop = watchReading({
    lines: () => [line as never],
    leafId: () => 5,
    atEnd: () => atEnd,
  });
});
afterEach(() => {
  stop();
  vi.unstubAllGlobals();
});

it("takes typing, scrolling and clicking at the end as reading", () => {
  fireEvent.keyDown(pane(), { key: "y" });
  fireEvent.wheel(pane());
  fireEvent.pointerDown(pane());
  expect(native.attentionSeen.mock.calls).toEqual(
    Array(3).fill(["claude:a", 3]),
  );
});

it("takes nothing else as reading", () => {
  for (const id of ["#out", "#beside"])
    fireEvent.pointerDown(document.querySelector(id) as HTMLElement);
  fireEvent.keyDown(pane(), { key: "Shift" });
  fireEvent.keyDown(pane(), { key: "Tab", ctrlKey: true });
  fireEvent.keyDown(pane(), { key: "c", metaKey: true });
  atEnd = false;
  fireEvent.wheel(pane());
  stop();
  atEnd = true;
  fireEvent.keyDown(pane(), { key: "y" });
  expect(native.attentionSeen).not.toHaveBeenCalled();
});
