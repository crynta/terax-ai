import { expect, it } from "vitest";
import {
  buildRows,
  changedParts,
  firstChange,
  lineKeys,
  indent,
  noteFor,
  shownLength,
  unfold,
  unfoldable,
} from "../../lib/rows";
import { byFolder } from "../../lib/files";
import { file, patch } from "../data";

it("keeps the names of lines below an edit", () => {
  const before = patch("a", [10, 10, " x", "-old", "+new", " y"]);
  const after = patch(
    "a",
    [1, 1, "+top"],
    [10, 11, " x", "-old", "+new", " y"],
  );
  expect(lineKeys("a", after.hunks)[1]).toEqual(lineKeys("a", before.hunks)[0]);
  const all = lineKeys("a", after.hunks).flat();
  expect(new Set(all).size).toBe(all.length);
});

it("lays out one page and says why a file has no lines", () => {
  const files = [
    file("a.ts"),
    file("b.ts", { status: "renamed", added: 0, removed: 0 }),
    file("c.bin", { binary: true }),
    file("d.ts"),
    file("e.png", { binary: true }),
    file("yarn.lock"),
  ];
  const rows = buildRows({
    folders: byFolder(files),
    folded: () => false,
    spacing: true,
    closed: (f) => ({ closed: f.path === "yarn.lock" }),
    patch: (f) =>
      f.path === "a.ts"
        ? patch("a.ts", [1, 1, "-a", "+b"])
        : f.path === "b.ts"
          ? patch("b.ts")
          : undefined,
    comments: [
      {
        id: "1",
        path: "a.ts",
        side: "old",
        start: 1,
        end: 1,
        quote: ["a"],
        text: "Why?",
      },
    ],
  });
  expect(rows.map((row) => row.kind)).toEqual([
    "folder",
    ...["file", "hunk", "line", "comment", "line", "end"],
    ...["file", "note", "end"],
    ...["file", "waiting", "end"],
    ...["file", "note", "end"],
    ...["file", "picture", "end"],
    "file",
  ]);
  expect(noteFor(files[1], patch("b.ts"))).toContain("Renamed");
});

it("shows a comment whose lines are gone at the end of its file", () => {
  const rows = buildRows({
    folders: byFolder([file("a.ts")]),
    folded: () => false,
    spacing: true,
    closed: () => ({ closed: false }),
    patch: () => patch("a.ts", [1, 1, "+b"]),
    comments: [
      {
        id: "1",
        path: "a.ts",
        side: "new",
        start: 90,
        end: 90,
        quote: ["a"],
        text: "Why?",
        stale: true,
      },
    ],
  });
  expect(rows.map((row) => row.kind).slice(-2)).toEqual(["comment", "end"]);
});

it("marks what differs in a replaced line, but not in a rewritten one", () => {
  const [hunk] = patch("a", [1, 1, "-const a = 1;", "+const a = 20;"]).hunks;
  expect(changedParts(hunk)).toEqual([
    [10, 11],
    [10, 12],
  ]);
  const [other] = patch("a", [1, 1, "-abcdef", "+uvwxyz"]).hunks;
  expect(changedParts(other)).toEqual([undefined, undefined]);
  const [uneven] = patch("a", [1, 1, "-abc", "+abd", "+abe"]).hunks;
  expect(changedParts(uneven).filter(Boolean)).toEqual([]);
});

it("opens the editor at the first changed line", () => {
  expect(firstChange(patch("a", [5, 7, " x", " y", "+z"]).hunks[0])).toBe(9);
  expect(firstChange(patch("a", [5, 7, " x", "-y"]).hunks[0])).toBe(8);
  expect(firstChange(patch("a", [1, 0, "-y"]).hunks[0])).toBe(1);
});

it("cuts data, not code", () => {
  expect(shownLength("x".repeat(900))).toBe(900);
  expect(shownLength("x".repeat(90_000))).toBe(400);
});

it("unfolds unchanged lines without losing which hunk it is", () => {
  const [hunk] = patch("a", [50, 60, " x", "-old", "+new", " y"]).hunks;
  expect(unfoldable(hunk, 200)).toEqual({ first: 20, count: 40 });
  expect(unfoldable(hunk, 55)).toEqual({ first: 5, count: 55 });
  expect(unfoldable(hunk)).toEqual({ first: 63, count: 40 });
  const above = unfold(hunk, "above", ["v", "w"]);
  expect(above).toMatchObject({ id: hunk.id, oldStart: 48, newStart: 58 });
  expect(above.lines.slice(0, 3)).toMatchObject([
    { text: "v", oldLine: 48, newLine: 58 },
    { text: "w", oldLine: 49, newLine: 59 },
    { text: "x", oldLine: 50, newLine: 60 },
  ]);
  const both = unfold(above, "below", ["z"]);
  expect(both.lines.at(-1)).toMatchObject({ oldLine: 53, newLine: 63 });
  const keys = lineKeys("a", [both])[0];
  expect(new Set(keys).size).toBe(keys.length);
});

it("offers more lines only where the file has them", () => {
  const kinds = (ended: boolean, ...lines: string[]) =>
    buildRows({
      folders: byFolder([file("src/a.ts")]),
      folded: () => false,
      spacing: true,
      ended: () => ended,
      closed: () => ({ closed: false }),
      patch: () => patch("src/a.ts", [5, 5, ...lines]),
      comments: [],
    });
  const more = [" a", "+b", " c", " d", " e"];
  expect(kinds(false, ...more).at(-2)?.kind).toBe("below");
  expect(kinds(true, ...more).some((row) => row.kind === "below")).toBe(false);
  expect(kinds(false, "+b", " c").some((r) => r.kind === "below")).toBe(false);
  expect(kinds(false, ...more).find((r) => r.kind === "hunk")).toMatchObject({
    above: 4,
  });
});

it("hides what is in a folded folder", () => {
  const rows = buildRows({
    folders: byFolder([file("a/1.ts"), file("a/2.ts"), file("b/3.ts")]),
    folded: (folder) => folder.path === "a",
    spacing: true,
    closed: () => ({ closed: true }),
    patch: () => undefined,
    comments: [],
  });
  expect(rows.map((row) => row.kind)).toEqual(["folder", "folder", "file"]);
});

it("says when only spacing changed", () => {
  const empty = patch("a.ts");
  expect(noteFor(file("a.ts"), empty, false)).toBe("Only spacing changed.");
  expect(noteFor(file("a.ts"), empty)).toBe("An empty file.");
});

it("knows how far a line is set in", () => {
  expect(indent("\t  a b")).toBe(4);
  expect(indent(" ".repeat(90))).toBe(24);
});
