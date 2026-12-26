import { expect, it } from "vitest";
import {
  breakdown,
  byFolder,
  fileKey,
  inBatches,
  inReadingOrder,
  MAX_OPEN_LINES,
  startsClosed,
} from "../../lib/files";
import { file } from "../data";

it("puts source first and generated files last", () => {
  const files = [
    "Cargo.lock",
    "README.md",
    "assets/logo.png",
    "src/a.test.ts",
    "src/a.ts",
    "web/dist/main.js",
    "tests/turns.rs",
    "src/z.rs",
  ].map((path) => file(path, { binary: path.endsWith("png") }));
  expect(inReadingOrder(files).map((f) => f.path)).toEqual([
    "src/a.ts",
    "src/z.rs",
    "src/a.test.ts",
    "tests/turns.rs",
    "README.md",
    "Cargo.lock",
    "assets/logo.png",
    "web/dist/main.js",
  ]);
});

it("lists files under their folders and lets lonely ones join up", () => {
  const paths = (...files: string[]) =>
    byFolder(files.map((path) => file(path))).map(({ path, files }) => [
      path,
      ...files.map((f) => f.path.slice(path ? path.length + 1 : 0)),
    ]);
  expect(
    paths("src/a/1.ts", "src/a/2.ts", "src/b/deep/3.ts", "src/c/4.ts", "x.ts"),
  ).toEqual([
    ["", "x.ts"],
    ["src", "b/deep/3.ts", "c/4.ts"],
    ["src/a", "1.ts", "2.ts"],
  ]);
  // Far apart, so each keeps its own folder.
  expect(paths("a/b/c/d/1.ts", "a/x/2.ts").map(([path]) => path)).toEqual([
    "a/b/c/d",
    "a/x",
  ]);
});

it("says what a change is made of by the names of its files", () => {
  const parts = breakdown([
    file("src/a.ts", { added: 10 }),
    file("src/b.rs", { added: 5 }),
    file("src/a.test.ts", { added: 3 }),
    file("src/git/review_tests.rs", { added: 4 }),
    file("src/git/tests.rs"),
    file("README.md"),
    file("tsconfig.json"),
    file("logo.png", { binary: true, added: 0, removed: 0 }),
    file("pnpm-lock.yaml", { added: 900 }),
  ]);
  expect(parts.map(({ kind, files, added }) => [kind, files, added])).toEqual([
    ["code", 2, 15],
    ["tests", 3, 8],
    ["docs", 1, 1],
    ["config", 1, 1],
    ["other", 1, 0],
    ["generated", 1, 900],
  ]);
});

it("closes generated, large and viewed files, and stops opening at a limit", () => {
  const files = [
    file("a.ts", { added: 2_900 }),
    file("big.ts", { added: 3_100 }),
    file("seen.ts"),
    ...Array.from({ length: 7 }, (_, i) => file(`${i}.ts`, { added: 2_900 })),
    file("yarn.lock"),
  ];
  const closed = startsClosed(files, (f) => f.path === "seen.ts");
  expect(closed.get("a.ts")).toBeUndefined();
  expect(closed.get("big.ts")).toBe("large");
  expect(closed.get("seen.ts")).toBe("viewed");
  expect(closed.get("yarn.lock")).toBe("generated");
  const open = files.filter((f) => !closed.has(f.path));
  expect(open.reduce((sum, f) => sum + f.added, 0)).toBeLessThan(
    MAX_OPEN_LINES,
  );
  expect(closed.get("6.ts")).toBe("large");
});

it("knows a viewed file by its contents on both sides", () => {
  const seen = fileKey(file("logo.png", { binary: true }));
  expect(fileKey(file("logo.png", { binary: true, status: "added" }))).toBe(
    seen,
  );
  expect(fileKey(file("logo.png", { after: "3" }))).not.toBe(seen);
  expect(fileKey(file("logo.png", { before: "3" }))).not.toBe(seen);
});

it("reads the first files on their own, and every file once", () => {
  const files = Array.from({ length: 200 }, (_, i) =>
    file(`${i}.ts`, { added: 100, removed: 0 }),
  );
  const batches = inBatches(files);
  expect(batches[0]).toHaveLength(20);
  expect(batches.flat()).toEqual(files);
  expect(Math.max(...batches.map((batch) => batch.length))).toBeLessThan(61);
});
