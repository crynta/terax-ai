import {
  breakdown,
  byFolder,
  type Folder,
  type Kind,
  kindOf,
  type ReviewFile,
  startsClosed,
} from "@/features/review/lib/files";
import { isViewed, readViewed, withViewed } from "@/features/review/lib/kept";
import { createMemo, createSignal, untrack } from "solid-js";

/** What is open, seen and left out in the files of one pull request. */
export function createFolds(options: {
  name: string;
  files(): readonly ReviewFile[];
}) {
  const { name } = options;
  const [folds, setFolds] = createSignal<ReadonlyMap<string, boolean>>(
    new Map(),
  );
  const [viewed, setViewed] = createSignal(readViewed());
  const [only, setOnly] = createSignal<Kind>();
  const set = (key: string, closed?: boolean) =>
    setFolds((folds) => {
      const next = new Map(folds);
      if (closed === undefined) next.delete(key);
      else next.set(key, closed);
      return next;
    });
  // A folder ends with a slash, so it is never taken for a file.
  const folderKey = (folder: Folder) => `${folder.path}/`;

  const seen = (file: ReviewFile) => isViewed(viewed(), name, file);
  const starts = createMemo(() => startsClosed(options.files(), seen));
  const closed = (file: ReviewFile) => {
    const why = starts().get(file.path);
    return { closed: folds().get(file.path) ?? why !== undefined, why };
  };
  const parts = createMemo(() => breakdown(options.files()));
  const kind = () => {
    const wanted = only();
    return parts().some((part) => part.kind === wanted) ? wanted : undefined;
  };
  const files = createMemo(() => {
    const wanted = kind();
    return wanted
      ? options.files().filter((file) => kindOf(file) === wanted)
      : options.files();
  });
  const folders = createMemo(() => byFolder(files()));
  const folded = (folder: Folder) => folds().get(folderKey(folder)) ?? false;

  return {
    seen,
    closed,
    parts,
    kind,
    choose: (kind: Kind) =>
      setOnly((only) => (only === kind ? undefined : kind)),
    files,
    folders,
    folded,
    fold: (file: ReviewFile, closed: boolean) => set(file.path, closed),
    foldFolder: (folder: Folder, closed: boolean) =>
      set(folderKey(folder), closed),
    anyOpen: () =>
      folders().some(
        (f) => !folded(f) && f.files.some((file) => !closed(file).closed),
      ),
    foldAll: (what: { files: boolean; folders: boolean }) =>
      setFolds(
        new Map([
          ...untrack(files).map((file) => [file.path, what.files] as const),
          ...untrack(folders).map((f) => [folderKey(f), what.folders] as const),
        ]),
      ),
    view(file: ReviewFile) {
      const on = !untrack(() => seen(file));
      setViewed((viewed) => withViewed(viewed, name, file, on));
      set(file.path);
    },
  };
}
