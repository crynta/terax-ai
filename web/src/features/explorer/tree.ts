import type { Meta, Node_Serialize } from "@/core/commands";
import { errorText } from "@/core/errorText";
import { pathBasename } from "@/core/pathParent";

export type TreeNodes = Record<string, Node_Serialize | undefined>;
export type Edit = { path: string; kind: "rename" | "file" | "dir" };
export type Row =
  | {
      kind: "entry";
      path: string;
      parent: string;
      depth: number;
      gitignored: boolean;
    }
  | { kind: "create"; path: string; depth: number; directory: boolean }
  | {
      kind: "status";
      path: string;
      depth: number;
      state: "loading" | "error" | "empty";
      message: string;
    };

export const rowKey = (row: Pick<Row, "kind" | "path">) =>
  `${row.kind}:${row.path}`;

export type TreeRows = ReturnType<typeof treeRows>;

export function treeRows(
  meta: Pick<Meta, "root" | "expanded" | "preferences">,
  nodes: TreeNodes,
  edit: Edit | null,
) {
  const rows: Row[] = [];
  const expanded = new Set(meta.expanded);
  const entries: Extract<Row, { kind: "entry" }>[] = [];
  const rowIndices = new Map<string, number>();
  const entryIndices = new Map<string, number>();

  function walk(path: string, depth: number, parentIgnored: boolean) {
    if (edit?.path === path && edit.kind !== "rename")
      rows.push({
        kind: "create",
        path,
        depth,
        directory: edit.kind === "dir",
      });
    const node = nodes[path];
    if (!node?.children) {
      rows.push({
        kind: "status",
        path,
        depth,
        state: node?.error ? "error" : "loading",
        message: node?.error ? errorText(node.error) : "Loading…",
      });
      return;
    }
    if (!node.children.length && !(edit?.path === path)) {
      rows.push({
        kind: "status",
        path,
        depth,
        state: "empty",
        message: meta.preferences.showHidden
          ? "Empty folder"
          : "No visible files",
      });
      return;
    }
    for (const child of node.children) {
      const entry = nodes[child]?.entry;
      if (!entry) continue;
      const gitignored = parentIgnored || entry.gitignored;
      const row = {
        kind: "entry",
        path: child,
        parent: path,
        depth,
        gitignored,
      } as const;
      entryIndices.set(child, entries.length);
      rowIndices.set(child, rows.length);
      entries.push(row);
      rows.push(row);
      if (expanded.has(child)) walk(child, depth + 1, gitignored);
    }
  }

  walk(meta.root, 0, false);
  return { rows, entries, rowIndices, entryIndices };
}

export function rootName(path: string, windows: boolean) {
  const stripped = path.replace(windows ? /[/\\]+$/ : /\/+$/, "");
  return pathBasename(stripped, windows) || path;
}

export function equalTreeRows(previous: TreeRows | undefined, next: TreeRows) {
  return (
    previous?.rows.length === next.rows.length &&
    next.rows.every((row, index) => {
      const old = previous.rows[index];
      if (row.path !== old.path || row.depth !== old.depth) return false;
      if (row.kind === "entry")
        return (
          old.kind === "entry" &&
          row.parent === old.parent &&
          row.gitignored === old.gitignored
        );
      if (row.kind === "create")
        return old.kind === "create" && row.directory === old.directory;
      return (
        old.kind === "status" &&
        row.state === old.state &&
        row.message === old.message
      );
    })
  );
}
