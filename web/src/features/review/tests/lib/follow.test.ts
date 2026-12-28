import { expect, it } from "vitest";
import { type Following, followNext, newest } from "../../lib/follow";
import type { Patch } from "../../lib/rows";
import { file, patch } from "../data";

const compare = (paths: string[], after: Patch[], before: Patch[]) => {
  const at = (all: Patch[]) => (path: string) =>
    all.find((p) => p.path === path);
  return newest(
    paths.map((path) => file(path)),
    at(after),
    at(before),
  );
};

it("finds the hunk that is new and not those that only moved", () => {
  const before = [patch("a.ts", [40, 40, "-old", "+new"])];
  const after = [patch("a.ts", [1, 1, "+top"], [40, 41, "-old", "+new"])];
  const { spot, fresh } = compare(["a.ts"], after, before);
  expect(spot).toEqual({ path: "a.ts", hunk: "1:+top" });
  expect(fresh.size).toBe(1);
});

it("prefers source over a lock file that changed with it", () => {
  const after = [
    patch("src/a.ts", [1, 1, "+a"]),
    patch("yarn.lock", [1, 1, "+b"]),
  ];
  expect(compare(["src/a.ts", "yarn.lock"], after, []).spot?.path).toBe(
    "src/a.ts",
  );
  expect(compare(["yarn.lock"], after, []).spot?.path).toBe("yarn.lock");
});

it("stays where it is when nothing new was written", () => {
  const same = patch("a.ts", [1, 1, "+a"]);
  expect(compare(["a.ts"], [same], [same]).spot).toBeUndefined();
  expect(
    compare(["a.ts"], [], [patch("a.ts", [1, 1, "+a"])]).spot,
  ).toBeUndefined();
});

it("pauses on touch, keeps paused, and resumes only when asked", () => {
  const off: Following = { on: false, paused: false };
  expect(followNext(off, "touch")).toBe(off);
  const on = followNext(off, "toggle");
  expect(on).toEqual({ on: true, paused: false });
  const paused = followNext(on, "touch");
  expect(paused).toEqual({ on: true, paused: true });
  expect(followNext(paused, "touch")).toBe(paused);
  expect(followNext(paused, "resume")).toEqual(on);
  expect(followNext(on, "toggle")).toEqual(off);
});
