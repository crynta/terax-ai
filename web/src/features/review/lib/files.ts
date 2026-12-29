import type { PageFile_Serialize } from "@/core/commands";

export type ReviewFile = PageFile_Serialize;

const generatedNames = new Set([
  "bun.lock",
  "bun.lockb",
  "cargo.lock",
  "composer.lock",
  "flake.lock",
  "gemfile.lock",
  "go.sum",
  "gradle.lockfile",
  "npm-shrinkwrap.json",
  "package-lock.json",
  "package.resolved",
  "pipfile.lock",
  "pnpm-lock.yaml",
  "podfile.lock",
  "poetry.lock",
  "pubspec.lock",
  "uv.lock",
  "yarn.lock",
]);
const generatedFolders =
  /(^|\/)(node_modules|vendor|dist|build|out|target|__generated__|generated|\.next)\//;
const generatedEndings =
  /(\.min\.(js|css)|\.map|\.snap|\.pb\.go|_pb2\.py|\.g\.dart|\.generated\.\w+)$/;

export const isGenerated = (path: string) => {
  const name = path.slice(path.lastIndexOf("/") + 1).toLowerCase();
  return (
    generatedNames.has(name) ||
    generatedFolders.test(path) ||
    generatedEndings.test(name)
  );
};

const picture = /\.(png|jpe?g|gif|webp|bmp|ico|avif)$/i;
export const isPicture = (file: ReviewFile) =>
  file.binary && picture.test(file.path);

const tests =
  /(^|\/)(tests?|__tests__|__mocks__|mocks?|spec|e2e|fixtures?)\/|[._-](tests?|specs?|mock|stories)\.\w+$|(^|\/)test_[^/]+$|(^|\/)tests?\.rs$/i;
const docs = /\.(md|mdx|txt|rst|adoc)$|(^|\/)(LICENSE|CHANGELOG|NOTICE)$/i;
const config =
  /\.(json|jsonc|ya?ml|toml|ini|cfg|conf|csv|tsv|xml|svg|plist)$|(^|\/)\.[^/]+$/i;

export type Kind = "code" | "tests" | "docs" | "config" | "other" | "generated";

/** In the order they are read. */
export const kinds: Record<Kind, string> = {
  code: "Code",
  tests: "Tests",
  docs: "Docs",
  config: "Config",
  other: "Other",
  generated: "Generated",
};
const order = Object.keys(kinds) as Kind[];

/** Told by its name alone, so it costs nothing to know. */
export function kindOf(file: ReviewFile): Kind {
  if (isGenerated(file.path)) return "generated";
  if (tests.test(file.path)) return "tests";
  if (file.binary || file.submodule) return "other";
  if (docs.test(file.path)) return "docs";
  return config.test(file.path) ? "config" : "code";
}

export type Lines = { added: number; removed: number };
export const linesOf = (files: readonly Lines[]) =>
  files.reduce<Lines>(
    (sum, file) => ({
      added: sum.added + file.added,
      removed: sum.removed + file.removed,
    }),
    { added: 0, removed: 0 },
  );

/** What a change is made of: how much of it is code, how much is tests. */
export function breakdown(files: readonly ReviewFile[]) {
  const parts = new Map<Kind, ReviewFile[]>();
  for (const file of files) {
    const kind = kindOf(file);
    parts.set(kind, [...(parts.get(kind) ?? []), file]);
  }
  return order.flatMap((kind) => {
    const files = parts.get(kind);
    return files ? [{ kind, files: files.length, ...linesOf(files) }] : [];
  });
}

export type Folder = {
  /** Empty for the top of the checkout. */
  path: string;
  files: ReviewFile[];
};

export const folderOf = (path: string) =>
  path.slice(0, Math.max(0, path.lastIndexOf("/")));

/**
 * Files under the folder they are in. A file alone in its folder joins its
 * neighbours one or two folders up, so a change that touches many places does
 * not become a list of folders.
 */
export function byFolder(files: readonly ReviewFile[]): Folder[] {
  const found = new Map<string, ReviewFile[]>();
  for (const file of files) {
    const folder = folderOf(file.path);
    found.set(folder, [...(found.get(folder) ?? []), file]);
  }
  const depth = (path: string) => path.split("/").length;
  const deepest = [...found.keys()].sort((a, b) => depth(b) - depth(a));
  for (const from of deepest) {
    const alone = found.get(from);
    if (alone?.length !== 1) continue;
    let up = from;
    for (let level = 0; level < 2; level += 1) {
      up = folderOf(up);
      if (!up) break;
      const near = [...found].some(
        ([other, { length }]) =>
          other === up ||
          (other !== from &&
            length === 1 &&
            other.startsWith(`${up}/`) &&
            depth(other) - depth(up) <= 2),
      );
      if (!near) continue;
      found.delete(from);
      found.set(up, [...(found.get(up) ?? []), ...alone]);
      break;
    }
  }
  const rank = new Map(files.map((f) => [f, order.indexOf(kindOf(f))]));
  const at = (file: ReviewFile) => rank.get(file) ?? 0;
  return [...found]
    .map(([path, files]) => ({
      path,
      files: files.sort((a, b) => at(a) - at(b) || (a.path < b.path ? -1 : 1)),
    }))
    .sort(
      (a, b) => at(a.files[0]) - at(b.files[0]) || (a.path < b.path ? -1 : 1),
    );
}

export const inReadingOrder = (files: readonly ReviewFile[]) =>
  byFolder(files).flatMap((folder) => folder.files);

/**
 * What a person has seen, by the contents of both sides. A commit or another
 * scope with the same contents keeps it. Any edit brings the file back.
 */
export const fileKey = (file: ReviewFile) =>
  `${file.path}\0${file.before}\0${file.after}`;

export const MAX_OPEN_LINES = 20_000;
export const LARGE_FILE_LINES = 3_000;

const changed = (file: ReviewFile) => file.added + file.removed;

/** Why a file starts closed, if it does. */
export type Closed = "generated" | "large" | "viewed";

export function startsClosed(
  files: readonly ReviewFile[],
  viewed: (file: ReviewFile) => boolean,
) {
  const closed = new Map<string, Closed>();
  let lines = 0;
  for (const file of files) {
    if (viewed(file)) closed.set(file.path, "viewed");
    else if (isGenerated(file.path)) closed.set(file.path, "generated");
    else if (
      changed(file) > LARGE_FILE_LINES ||
      lines + changed(file) > MAX_OPEN_LINES
    )
      closed.set(file.path, "large");
    else lines += changed(file);
  }
  return closed;
}

/** Files to read together: soon enough to show, few enough requests. */
export function inBatches(files: readonly ReviewFile[], first = 2_000) {
  const batches: ReviewFile[][] = [];
  let lines = Number.POSITIVE_INFINITY;
  for (const file of files) {
    const limit = batches.length > 1 ? 5_000 : first;
    const last = batches.at(-1);
    if (!last || last.length >= 60 || lines + changed(file) > limit) {
      batches.push([file]);
      lines = changed(file);
    } else {
      last.push(file);
      lines += changed(file);
    }
  }
  return batches;
}
