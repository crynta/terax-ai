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

export default budgets.map(({ window, incremental, path, ...check }) => {
  let files;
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
    if (incremental) {
      const entries = files.map((file) => `<script type="module" src="/${file}"></script>`);
      const trace = traceStartup(entries.join(""), readChunk);
      if (trace.missing.length) throw new Error("Missing terminal files: " + trace.missing.join(", "));
      files = [...trace.files.keys()].filter((file) => !windows["index.html"].trace.files.has(file));
    }
  }
  return { ...check, path: files.map(assetPattern) };
});
