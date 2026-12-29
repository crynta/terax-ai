import { afterEach, expect, it, vi } from "vitest";
import { cardOrigins, moveCards } from "../cardMotion";

afterEach(() => vi.unstubAllGlobals());

const rect = (left: number, top: number, width: number, height: number) => ({
  left,
  top,
  width,
  height,
});
const full = rect(0, 0, 100, 100);

it("brings a new card in from the side it stands on", () => {
  const split = (now: typeof full, added: typeof full) =>
    cardOrigins(
      new Map([[1, full]]),
      new Map([
        [1, now],
        [2, added],
      ]),
    );
  const right = split(rect(0, 0, 50, 100), rect(50, 0, 50, 100));
  expect(right.get(1)).toEqual(full);
  expect(right.get(2)).toEqual(rect(100, 0, 50, 100));
  const below = split(rect(0, 0, 100, 50), rect(0, 50, 100, 50));
  expect(below.get(2)).toEqual(rect(0, 100, 100, 50));
  const left = split(rect(50, 0, 50, 100), rect(0, 0, 50, 100));
  expect(left.get(2)).toEqual(rect(-50, 0, 50, 100));
  const above = split(rect(0, 50, 100, 50), rect(0, 0, 100, 50));
  expect(above.get(2)).toEqual(rect(0, -50, 100, 50));
});

it("lets the others take the room of a closed card and leaves the rest alone", () => {
  const before = new Map([
    [1, rect(0, 0, 50, 100)],
    [2, rect(50, 0, 50, 50)],
    [3, rect(50, 50, 50, 50)],
  ]);
  const after = new Map([
    [1, rect(0, 0, 50, 100)],
    [2, rect(50, 0, 50, 100)],
  ]);
  expect([...cardOrigins(before, after)]).toEqual([[2, rect(50, 0, 50, 50)]]);
  // Another workspace, a dragged divider and a moved tab change at once.
  expect(cardOrigins(before, new Map([[9, full]])).size).toBe(0);
  const dragged = new Map(before).set(1, rect(0, 0, 40, 100));
  expect(cardOrigins(before, dragged).size).toBe(0);
});

it("moves only the frames, and nothing for people who want less motion", () => {
  let reduced = false;
  vi.stubGlobal("matchMedia", () => ({ matches: reduced }));
  const frame = (name: number) => {
    const element = document.createElement("div");
    element.dataset.name = String(name);
    element.animate = vi.fn() as never;
    return element;
  };
  const frames = [frame(1), frame(2)];
  const move = () =>
    moveCards(
      frames,
      new Map([[1, full]]),
      new Map([
        [1, rect(0, 0, 50, 100)],
        [2, rect(50, 0, 50, 100)],
      ]),
    );
  move();
  expect(frames[1].animate).toHaveBeenCalledExactlyOnceWith(
    [
      { left: "100%", top: "0%", right: "-50%", bottom: "0%" },
      { left: "50%", top: "0%", right: "0%", bottom: "0%" },
    ],
    expect.objectContaining({ duration: 260 }),
  );
  reduced = true;
  move();
  expect(frames[0].animate).toHaveBeenCalledOnce();
});
