// @vitest-environment node
import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, posix } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, expect, test } from "vitest";
import {
  analyzeDist,
  chunkName,
  packagesFromMap,
  parseHtmlAssets,
  type StartupTrace,
  traceStartup,
  WINDOW_HTML,
} from "../../../../../scripts/dist-graph.mjs";

const webRoot = fileURLToPath(new URL("../../../..", import.meta.url));
const editorPackage =
  /^(?:@codemirror\/|@lezer\/|@replit\/codemirror-|@uiw\/(?:codemirror-|react-codemirror$)|codemirror(?:-|$)|vscode-(?:jsonrpc$|languageserver-))/;
const requiredEditorPackages = [
  "@codemirror/view",
  "@codemirror/lang-javascript",
  "@codemirror/legacy-modes",
  "@codemirror/merge",
  "@replit/codemirror-vim",
  "codemirror-languageserver",
];

const markdownPackages = [
  "remark-parse",
  "mdast-util-gfm",
  "micromark-extension-gfm",
  "rehype-raw",
  "rehype-sanitize",
];

function startupEditorPackages(trace: StartupTrace) {
  return [...trace.files].flatMap(([file, { packages }]) =>
    [...(packages ?? [])]
      .filter((name) => editorPackage.test(name))
      .map((name) => `${file}: ${name}`),
  );
}

let outDir = "";

beforeAll(() => {
  outDir = mkdtempSync(join(tmpdir(), "terax-solid-editor-startup-"));
  execFileSync(
    process.execPath,
    [
      join(webRoot, "../node_modules/vite/bin/vite.js"),
      "build",
      "--outDir",
      outDir,
      "--emptyOutDir",
      "--sourcemap",
      "--logLevel",
      "error",
    ],
    {
      cwd: webRoot,
      env: { ...process.env, NODE_ENV: "production" },
      stdio: "pipe",
      timeout: 90_000,
    },
  );
}, 100_000);

afterAll(() => {
  if (outDir) rmSync(outDir, { recursive: true, force: true });
});

test.each(WINDOW_HTML)("%s keeps editor packages out of startup", (html) => {
  const { trace } = analyzeDist(outDir, [html])[html];
  expect(trace.missing).toEqual([]);
  expect(trace.files.size).toBeGreaterThan(0);
  for (const [file, { code, packages }] of trace.files) {
    // Vite and Rolldown generate these helpers without source modules.
    if (["preload-helper", "rolldown-runtime"].includes(chunkName(file)))
      continue;
    // A chunk that only forwards static imports has no mapped code. Its
    // dependencies are still checked through the startup trace.
    if (/^(?:\s*import\s*["'][^"']+["'];?\s*)+$/.test(code)) continue;
    expect(packages, `missing sourcemap for ${file}`).not.toBeNull();
  }
  expect(startupEditorPackages(trace)).toEqual([]);
  for (const { packages } of trace.files.values()) {
    for (const name of markdownPackages)
      expect(packages?.has(name)).toBeFalsy();
  }
});

test("opens asset previews without reaching the text editor bundle", () => {
  const readChunk = (file: string) => {
    const path = join(outDir, file);
    return existsSync(path) ? readFileSync(path, "utf8") : null;
  };
  const sources = readdirSync(join(outDir, "assets"))
    .filter((file) => file.endsWith(".js.map"))
    .map((file) => {
      const map = readChunk(`assets/${file}`);
      return {
        chunk: `assets/${file.slice(0, -4)}`,
        sources: (JSON.parse(map ?? "{}").sources ?? []) as string[],
      };
    });
  const fileChunk = sources.find((map) =>
    map.sources.some((source) => source.endsWith("/editor/FilePane.tsx")),
  )?.chunk;
  const textChunk = sources.find((map) =>
    map.sources.some((source) => source.endsWith("/editor/TextFilePane.tsx")),
  )?.chunk;
  if (!fileChunk || !textChunk)
    throw new Error("Editor pane chunks are missing");

  const trace = traceStartup(
    `<script type="module" src="/${fileChunk}"></script>`,
    readChunk,
  );
  expect(trace.missing).toEqual([]);
  expect(trace.files.has(textChunk)).toBe(false);
  expect(startupEditorPackages(trace)).toEqual([]);
  for (const { packages } of trace.files.values()) {
    for (const name of markdownPackages)
      expect(packages?.has(name)).toBeFalsy();
  }
});

test("ships the editor stack and detects a stray static edge to its bundle", () => {
  const chunks = readdirSync(join(outDir, "assets"))
    .filter((file) => file.endsWith(".js.map"))
    .map((file) => {
      const path = `assets/${file}`;
      return {
        file: path.slice(0, -4),
        packages: packagesFromMap(readFileSync(join(outDir, path), "utf8")),
      };
    });

  const emitted = new Set(
    chunks.flatMap(({ packages }) => [...(packages ?? [])]),
  );
  for (const name of [...requiredEditorPackages, ...markdownPackages]) {
    expect(emitted, `missing lazy package ${name}`).toContain(name);
  }
  expect(emitted).not.toContain("mdast-util-to-markdown");

  const lazyEditor = chunks.find(({ packages }) =>
    packages?.has("@codemirror/view"),
  );
  if (!lazyEditor) throw new Error("CodeMirror view chunk is missing");
  const html = readFileSync(join(outDir, "index.html"), "utf8");
  const entry = parseHtmlAssets(html).scripts[0].replace(/^\//, "");
  const trace = traceStartup(html, (file) => {
    const path = join(outDir, file);
    if (!existsSync(path)) return null;
    const text = readFileSync(path, "utf8");
    if (file !== entry) return text;
    const specifier = posix.relative(posix.dirname(file), lazyEditor.file);
    return `import "./${specifier}";\n${text}`;
  });

  expect(startupEditorPackages(trace)).toContain(
    `${lazyEditor.file}: @codemirror/view`,
  );
});
