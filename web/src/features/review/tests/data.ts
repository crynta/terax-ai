import type { ReviewFile } from "../lib/files";
import type { Patch } from "../lib/rows";

export const file = (path: string, patch: Partial<ReviewFile> = {}) =>
  ({
    path,
    oldPath: null,
    status: "modified",
    added: 1,
    removed: 1,
    binary: false,
    symlink: false,
    submodule: false,
    before: `${path}-1`,
    after: `${path}-2`,
    conflict: false,
    ...patch,
  }) as ReviewFile;

/** Hunks from text: " same", "-gone", "+new". Each starts at its own line. */
export function patch(
  path: string,
  ...hunks: [oldStart: number, newStart: number, ...lines: string[]][]
): Patch {
  return {
    path,
    truncated: false,
    hunks: hunks.map(([oldStart, newStart, ...lines]) => {
      let [old, next] = [oldStart, newStart];
      return {
        id: `${oldStart}:${lines.join("|")}`,
        header: `@@ -${oldStart} +${newStart} @@`,
        oldStart,
        oldLines: lines.filter((line) => line[0] !== "+").length,
        newStart,
        newLines: lines.filter((line) => line[0] !== "-").length,
        added: lines.filter((line) => line[0] === "+").length,
        removed: lines.filter((line) => line[0] === "-").length,
        lines: lines.map((line) => ({
          kind:
            line[0] === "+" ? "add" : line[0] === "-" ? "remove" : "context",
          text: line.slice(1),
          oldLine: line[0] === "+" ? null : old++,
          newLine: line[0] === "-" ? null : next++,
          noNewline: false,
        })),
      };
    }),
  };
}
