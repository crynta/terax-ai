import {
  autocompletion,
  CompletionContext,
  completionStatus,
} from "@codemirror/autocomplete";
import { EditorView } from "@codemirror/view";
import { expect, it, vi } from "vitest";
import {
  completeShellPath,
  pathCompletionResult,
} from "../../../block/lib/completeShellPath";
import { shellWordAt } from "../../../block/lib/shellWord";

const current = () => true;
type List = Parameters<typeof completeShellPath>[4];

it.each([
  ["lib/ma", "/repo/", false, "/repo/lib/", "lib/main.ts"],
  ["/lib/ma", "/repo", false, "/lib/", "/lib/main.ts"],
  ["lib\\ma", "D:\\repo\\", true, "D:/repo/lib/", "lib/main.ts"],
  ["C:\\lib\\ma", "D:/repo", true, "C:/lib/", "C:/lib/main.ts"],
  ["\\lib\\ma", "D:/repo", true, "D:/lib/", "/lib/main.ts"],
  ["/lib/ma", "D:\\repo", true, "D:/lib/", "/lib/main.ts"],
  ["\\\\host\\share\\ma", "D:/", true, "//host/share/", "//host/share/main.ts"],
  ["\\lib\\ma", "//host/share/repo", true, "//host/share/lib/", "/lib/main.ts"],
] as const)(
  "resolves %s from %s without rewriting the typed root",
  async (token, cwd, windows, directory, insert) => {
    const list = vi
      .fn<List>()
      .mockResolvedValue([{ name: "main.ts", kind: "file" }]);
    const result = await completeShellPath(token, cwd, windows, current, list);
    expect(list).toHaveBeenCalledExactlyOnceWith(directory, false);
    expect(result?.options[0].apply).toBe(insert);
  },
);

it.each([
  "~/src",
  "$HOME/src",
  "D:lib\\ma",
  "D:ma",
  "D:",
  "\\\\host",
  "\\\\host\\sh",
])("does not list an ambiguous path for %s", async (token) => {
  const list = vi.fn<List>().mockResolvedValue([]);
  expect(
    await completeShellPath(token, "C:/repo", true, current, list),
  ).toBeNull();
  expect(list).not.toHaveBeenCalled();
});

it("filters the initial listing locally until its directory or visibility changes", async () => {
  const list = vi.fn<List>().mockResolvedValue([
    { name: "main file", kind: "file" },
    { name: "More", kind: "dir" },
    { name: "mirror", kind: "symlink" },
  ]);
  let active = true;
  const result = await completeShellPath(
    "m",
    "/repo",
    false,
    () => active,
    list,
  );
  expect(result?.options.map((entry) => entry.label)).toEqual([
    "More/",
    "main file",
    "mirror",
  ]);
  expect(result?.update("Ma")?.options[0].apply).toBe("main\\ file");
  expect(result?.update("More/")).toBeNull();
  expect(result?.update("")).toBeNull();
  active = false;
  expect(result?.update("mi")).toBeNull();
  expect(list).toHaveBeenCalledExactlyOnceWith("/repo", false);
  const hidden = await completeShellPath(".", "/repo", false, current, list);
  expect(list).toHaveBeenLastCalledWith("/repo", true);
  expect(hidden?.update("")).toBeNull();
});

it("refreshes truncated lists when a previously omitted match can appear", async () => {
  const list = vi.fn<List>().mockResolvedValue(
    Array.from({ length: 201 }, (_, index) => ({
      name: `f${index}`,
      kind: "file",
    })),
  );
  const result = await completeShellPath("f", "/repo", false, current, list);
  expect(result?.options).toHaveLength(200);
  expect(result?.update("f200")).toBeNull();
});

it("ignores failed reads and results that outlive the prompt", async () => {
  const list = vi
    .fn<List>()
    .mockRejectedValueOnce(new Error("gone"))
    .mockResolvedValueOnce([]);
  expect(await completeShellPath("", "/repo", false, current, list)).toBeNull();
  let active = true;
  const pending = completeShellPath("", "/repo", false, () => active, list);
  active = false;
  expect(await pending).toBeNull();
});

it("replaces a whole quoted argument and continues completing inside a directory", async () => {
  const doc = 'cd "My old" next';
  const word = shellWordAt(doc, 6, true);
  const paths = await completeShellPath(
    word.text,
    "C:/repo",
    true,
    current,
    async () => [{ name: "My Docs", kind: "dir" }],
  );
  if (!paths) throw new Error("Missing directory");
  let active = true;
  const result = pathCompletionResult(word, paths, true, () => active);
  const option = result.options[0];
  const view = new EditorView({
    doc,
    extensions: autocompletion({ override: [() => null] }),
  });
  try {
    const ctx = new CompletionContext(view.state, 6, false);
    expect(result.update?.(result, 3, 11, ctx)?.to).toBe(11);
    active = false;
    expect(result.update?.(result, 3, 11, ctx)).toBeNull();
    active = true;
    if (typeof option.apply !== "function" || result.to == null)
      throw new Error("Missing directory action");
    option.apply(view, option, result.from, result.to);
    expect(view.state.doc.toString()).toBe("cd 'My Docs/' next");
    expect(view.state.selection.main.head).toBe("cd 'My Docs/'".length);
    expect(completionStatus(view.state)).toBe("pending");
  } finally {
    view.destroy();
  }
});
