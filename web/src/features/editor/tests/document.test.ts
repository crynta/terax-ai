import type { ReadResult } from "@/core/commands";
import type {
  EditorFileRead_Serialize as EditorFileRead,
  EditorFileVersion,
  EditorSaveResult,
} from "@/core/editorBindings";
import { createFileDocument } from "@/features/editor/document";
import { describe, expect, it, vi } from "vitest";

function text(
  content: string,
  mtime = 1,
): Extract<ReadResult, { kind: "text" }> {
  return {
    kind: "text",
    content,
    mtime,
    size: new TextEncoder().encode(content).length,
  };
}

function diskRead(file: ReadResult): EditorFileRead {
  // Stable stand-in for the fingerprint supplied by Rust.
  return {
    file,
    version:
      file.kind === "text" ? { hash: file.content, size: file.size } : null,
  };
}

function savedVersion(content: string, mtime: number): EditorSaveResult {
  return {
    kind: "saved",
    version: { hash: content, size: text(content).size },
    mtime,
  };
}

function fixture(initial: ReadResult = text("first\r\n")) {
  let disk = initial;
  const read = vi.fn(async () => diskRead(disk));
  const write = vi.fn(
    async (
      content: string,
      expected: EditorFileVersion | null,
    ): Promise<EditorSaveResult> => {
      const current = diskRead(disk).version;
      if (expected && current?.hash !== expected.hash)
        return { kind: "changed" };
      const mtime = disk.kind === "text" ? disk.mtime + 1 : 1;
      disk = text(content, mtime);
      return savedVersion(content, mtime);
    },
  );
  const saveCopy = vi.fn(async () => {});
  const state = vi.fn();
  const dirty = vi.fn();
  const conflict = vi.fn();
  const saved = vi.fn();
  const error = vi.fn();
  const doc = createFileDocument(
    { read, write, saveCopy },
    {
      state,
      dirty,
      conflict,
      saved,
      error,
      autoSaveDelay: () => null,
    },
  );
  return {
    state,
    dirty,
    conflict,
    saved,
    doc,
    write,
    saveCopy,
    read,
    changeDisk(value: ReadResult) {
      disk = value;
    },
  };
}

describe("file document", () => {
  it("opens UTF-8 text, tracks edits, and restores CRLF and Unicode on save", async () => {
    const { doc, state, write, dirty, saved } = fixture(
      text("\uFEFFfirst\r\n"),
    );
    await doc.load();
    expect(state).toHaveBeenLastCalledWith({
      ...text("\uFEFFfirst\r\n"),
      content: "\uFEFFfirst\n",
    });
    doc.change("\uFEFFcafé 🦀\n");
    expect(dirty).toHaveBeenLastCalledWith(true);
    expect(await doc.save()).toBe(true);
    expect(write).toHaveBeenCalledWith(
      "\uFEFFcafé 🦀\r\n",
      diskRead(text("\uFEFFfirst\r\n")).version,
    );
    expect(dirty).toHaveBeenLastCalledWith(false);
    expect(saved).toHaveBeenCalledOnce();
    doc.change("another\n");
    expect(await doc.save()).toBe(true);
  });

  it("loads clean external changes and blocks saving a draft over an external write", async () => {
    const { doc, state, conflict, changeDisk, write } = fixture();
    await doc.load();
    changeDisk(text("external\n", 2));
    await doc.load();
    expect(state).toHaveBeenLastCalledWith(text("external\n", 2));

    doc.change("draft\n");
    changeDisk(text("reviewed write\n", 3));
    await doc.load();
    expect(conflict).toHaveBeenLastCalledWith("changed");
    expect(await doc.save()).toBe(false);
    expect(write).not.toHaveBeenCalled();

    await doc.load(true);
    expect(state).toHaveBeenLastCalledWith(text("reviewed write\n", 3));
    expect(conflict).toHaveBeenLastCalledWith(null);
  });

  it("surfaces a native conflict before any watcher event reaches the editor", async () => {
    const { doc, changeDisk, conflict, dirty, write } = fixture(
      text("first\n", 1),
    );
    await doc.load();
    doc.change("draft\n");
    changeDisk(text("other\n", 1));
    expect(await doc.save()).toBe(false);
    expect(conflict).toHaveBeenLastCalledWith("changed");
    expect(dirty).toHaveBeenLastCalledWith(true);
    expect(write).toHaveBeenCalledExactlyOnceWith(
      "draft\n",
      diskRead(text("first\n")).version,
    );
    expect(await doc.save(true)).toBe(true);
    expect(write).toHaveBeenLastCalledWith("draft\n", null);
  });

  it("keeps typing during an in-flight write and saves only its captured snapshot", async () => {
    const { doc, write, dirty, saved } = fixture();
    await doc.load();
    doc.change("first edit\n");
    let complete: (() => void) | undefined;
    write.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          complete = () => resolve(savedVersion("first edit\r\n", 2));
        }),
    );
    const saving = doc.save();
    await vi.waitFor(() =>
      expect(write).toHaveBeenCalledWith(
        "first edit\r\n",
        diskRead(text("first\r\n")).version,
      ),
    );
    doc.change("second edit\n");
    complete?.();
    await saving;
    expect(saved).toHaveBeenCalledExactlyOnceWith("first edit\n");
    expect(dirty).toHaveBeenCalledExactlyOnceWith(true);
    expect(await doc.save(true)).toBe(true);
    expect(write).toHaveBeenLastCalledWith("second edit\r\n", null);
    expect(dirty).toHaveBeenLastCalledWith(false);
  });

  it("saves a new copy without clearing the original tab’s dirty state", async () => {
    const { doc, dirty, saveCopy, write } = fixture();
    await doc.load();
    doc.change("copy me\n");
    expect(await doc.saveAs("/workspace/new.txt")).toBe(true);
    expect(saveCopy).toHaveBeenCalledExactlyOnceWith(
      "/workspace/new.txt",
      "copy me\r\n",
    );
    expect(write).not.toHaveBeenCalled();
    expect(dirty).toHaveBeenLastCalledWith(true);
  });

  it("forces a large-file read only after Open anyway", async () => {
    const { doc, read, state } = fixture({
      kind: "toolarge",
      size: 12_000_000,
      limit: 10_000_000,
    });
    await doc.load();
    expect(read).toHaveBeenLastCalledWith(false);
    read.mockResolvedValueOnce(diskRead(text("large file\n")));
    await doc.load(false, true);
    expect(read).toHaveBeenLastCalledWith(true);
    expect(state).toHaveBeenLastCalledWith(text("large file\n"));
  });

  it("keeps the draft if the user types while a requested reload is in flight", async () => {
    const { doc, state, read, conflict } = fixture();
    await doc.load();
    doc.change("draft\n");
    let resolve!: (result: EditorFileRead) => void;
    read.mockImplementationOnce(
      () =>
        new Promise((complete) => {
          resolve = complete;
        }),
    );
    const reloading = doc.load(true);
    doc.change("new draft\n");
    resolve(diskRead(text("reviewed write\n", 2)));
    await reloading;
    expect(state).toHaveBeenCalledTimes(1);
    expect(conflict).toHaveBeenLastCalledWith("changed");
  });
});
