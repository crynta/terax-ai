import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join, matchesGlob, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { analyzeDist, traceStartup } from "./dist-graph.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const dist = resolve(process.env.TERAX_SIZE_DIST ?? join(root, "dist"));
const budgets = JSON.parse(readFileSync(join(root, ".size-limit.json"), "utf8"));
const windows = analyzeDist(dist);
const assets = readdirSync(join(dist, "assets")).map((name) => "assets/" + name);

function readChunk(file) {
  const path = join(dist, file);
  return existsSync(path) ? readFileSync(path, "utf8") : null;
}

// Size Limit expands each filename as a glob, including its parent directories.
function assetPattern(file) {
  const absolute = join(dist, file).replaceAll(sep, "/");
  return absolute.replace(/[\\()[\]{}*?|]/g, "\\$&");
}

// Chunks that only a lazy root pulls in: every importer is inside the set.
// A chunk shared with the rest of the app stays out, so it still counts there.
const references = new Map(
  assets.map((file) => {
    const code = file.endsWith(".js") ? (readChunk(file) ?? "") : "";
    return [file, assets.filter((other) => other !== file && code.includes(other.slice(7)))];
  }),
);
function exclusiveClosure(pattern) {
  const set = new Set(assets.filter((file) => matchesGlob(file, pattern)));
  // The lazy importer lists mermaid's chunks as preload hints; that is not sharing.
  const roots = new Set(set);
  const gate = assets.filter((file) => [...roots].some((root) => references.get(file).includes(root)));
  const queue = [...set];
  while (queue.length) for (const dep of references.get(queue.pop())) if (!set.has(dep)) set.add(dep), queue.push(dep);
  for (let changed = true; changed; ) {
    changed = false;
    for (const file of set) {
      if (matchesGlob(file, pattern)) continue;
      if (assets.some((other) => !set.has(other) && !gate.includes(other) && references.get(other).includes(file))) set.delete(file), (changed = true);
    }
  }
  return set;
}

export default budgets.map(({ window, incremental, path, only, except, ...check }) => {
  let files;
  if (only) {
    files = [...exclusiveClosure(only)];
    if (!files.length) throw new Error("No built assets match " + only);
    return { ...check, path: files.map(assetPattern) };
  }
  if (window) {
    const trace = windows[window].trace;
    if (trace.missing.length) throw new Error("Missing startup files: " + trace.missing.join(", "));
    files = [...trace.files.keys()];
  } else {
    files = path.flatMap((pattern) => {
      const matches = assets.filter((file) => matchesGlob(file, pattern));
      if (!matches.length) throw new Error("No built assets match " + pattern);
      return matches;
    });
    if (except) {
      const lazy = exclusiveClosure(except);
      files = files.filter((file) => !lazy.has(file));
    }
    if (incremental) {
      const entries = files.map((file) => `<script type="module" src="/${file}"></script>`);
      const trace = traceStartup(entries.join(""), readChunk);
      if (trace.missing.length) throw new Error("Missing terminal files: " + trace.missing.join(", "));
      files = [...trace.files.keys()].filter((file) => !windows["index.html"].trace.files.has(file));
    }
  }
  return { ...check, path: files.map(assetPattern) };
});
