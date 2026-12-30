import type { ReadResult } from "@/core/commands";
import type {
  EditorFileRead_Serialize as EditorFileRead,
  EditorFileVersion,
  EditorSaveResult,
} from "@/core/editorBindings";
import { errorText } from "@/core/errorText";
import {
  detectEol,
  type Eol,
  normalizeToLf,
  restoreEol,
} from "@/features/editor/lib/eol";

export const FORCE_READ_LIMIT = 50 * 1024 * 1024;
export type DocumentState =
  | (ReadResult & { pdfVersion?: EditorFileVersion })
  | { kind: "loading" }
  | { kind: "error"; message: string };
export type DocumentConflict = "changed" | "unavailable";

type Draft = {
  base: Extract<ReadResult, { kind: "text" }>;
  version: EditorFileVersion;
  eol: Eol;
  buffer: string;
  saved: string;
  force: boolean;
};

type DocumentIO = {
  read(force: boolean): Promise<EditorFileRead>;
  write(
    content: string,
    expected: EditorFileVersion | null,
  ): Promise<EditorSaveResult>;
  saveCopy(path: string, content: string): Promise<void>;
};

type DocumentEvents = {
  state(state: DocumentState): void;
  dirty(dirty: boolean): void;
  conflict(conflict: DocumentConflict | null): void;
  saved(): void;
  error(reason: unknown): void;
  autoSaveDelay(): number | null;
};

export function createFileDocument(
  io: DocumentIO,
  events: DocumentEvents,
  draft?: Draft,
) {
  let state: DocumentState = draft
    ? { ...draft.base, content: draft.buffer }
    : { kind: "loading" };
  let version = draft?.version ?? null;
  let saved = draft?.saved ?? "";
  let buffer = draft?.buffer ?? "";
  let eol = draft?.eol ?? "\n";
  let dirty = !!draft;
  let force = draft?.force ?? false;
  if (draft) events.state(state);
  let closed = false;
  let conflict: DocumentConflict | null = null;
  let refreshQueued = false;
  let write: Promise<boolean> | undefined;
  let reads = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function setConflict(next: DocumentConflict | null) {
    if (conflict !== next) events.conflict(next);
    conflict = next;
  }

  function setState(next: DocumentState) {
    state = next;
    events.state(next);
  }

  function updateDirty() {
    const next = buffer !== saved;
    if (dirty !== next) events.dirty(next);
    dirty = next;
  }

  function adopt({ file: result, version: diskVersion }: EditorFileRead) {
    version = diskVersion;
    if (result.kind === "text") {
      eol = detectEol(result.content);
      saved = buffer = normalizeToLf(result.content);
      setState({ ...result, content: saved });
    } else {
      saved = buffer = "";
      setState(
        result.kind === "binary" && diskVersion
          ? { ...result, pdfVersion: diskVersion }
          : result,
      );
    }
    updateDirty();
    setConflict(null);
  }

  async function load(discard = false, openAnyway = false) {
    if (closed) return;
    if (write) {
      refreshQueued = true;
      return;
    }
    if (openAnyway) {
      force = true;
      setState({ kind: "loading" });
    }
    const request = ++reads;
    const wasBuffer = buffer;
    try {
      const disk = await io.read(force);
      const result = disk.file;
      if (closed || request !== reads) return;
      if (state.kind === "text" && (!discard || buffer !== wasBuffer)) {
        if (
          version &&
          version.hash === disk.version?.hash &&
          version.size === disk.version.size
        ) {
          setConflict(null);
          return;
        }
        if (
          result.kind === "text" &&
          normalizeToLf(result.content) === buffer
        ) {
          version = disk.version;
          eol = detectEol(result.content);
          saved = buffer;
          updateDirty();
          setConflict(null);
          return;
        }
        if (dirty) {
          setConflict("changed");
          return;
        }
      }
      adopt(disk);
    } catch (error) {
      if (closed || request !== reads) return;
      if (state.kind === "text") setConflict("unavailable");
      else setState({ kind: "error", message: errorText(error) });
    }
  }

  const cancelAutosave = () => clearTimeout(timer);

  function scheduleAutosave() {
    cancelAutosave();
    const delay = events.autoSaveDelay();
    if (dirty && !conflict && delay !== null) {
      timer = setTimeout(() => void save().catch(events.error), delay);
    }
  }

  function change(next: string) {
    if (closed || state.kind !== "text") return;
    buffer = next;
    updateDirty();
    scheduleAutosave();
  }

  async function commit(overwrite: boolean, format?: () => Promise<void>) {
    if (!overwrite && !version) {
      setConflict("unavailable");
      return false;
    }
    const snapshot = buffer;
    if (dirty || format) {
      const result = await io.write(
        restoreEol(snapshot, eol),
        overwrite ? null : version,
      );
      if (closed) return false;
      if (result.kind !== "saved") {
        setConflict(result.kind);
        return false;
      }
      version = result.version;
      saved = snapshot;
      updateDirty();
      setConflict(null);
      events.saved();
    }
    if (format) {
      await format();
      if (closed) return false;
      const disk = await io.read(force);
      const result = disk.file;
      if (closed) return false;
      if (result.kind === "text") {
        if (buffer === snapshot) adopt(disk);
        else {
          version = disk.version;
          eol = detectEol(result.content);
          saved = normalizeToLf(result.content);
          updateDirty();
        }
      }
    }
    return true;
  }

  async function save(
    overwrite = false,
    format?: () => Promise<void>,
  ): Promise<boolean> {
    cancelAutosave();
    if (write) await write;
    if (closed || state.kind !== "text") return false;
    if (!dirty && !format) return true;
    if (!overwrite && conflict) return false;
    if (write) return save(overwrite, format);
    ++reads;
    const pending = commit(overwrite, format);
    write = pending;
    try {
      return await pending;
    } finally {
      write = undefined;
      if (refreshQueued) {
        refreshQueued = false;
        void load();
      }
    }
  }

  async function saveAs(path: string) {
    if (closed || state.kind !== "text") return false;
    await io.saveCopy(path, restoreEol(buffer, eol));
    return !closed;
  }

  return {
    load,
    change,
    save,
    saveAs,
    cancelAutosave,
    draft(): Draft | undefined {
      return dirty && state.kind === "text" && version
        ? { base: state, version, eol, buffer, saved, force }
        : undefined;
    },
    close() {
      closed = true;
      cancelAutosave();
    },
  };
}
