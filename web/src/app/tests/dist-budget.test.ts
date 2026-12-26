// @vitest-environment node
import { execFileSync } from "node:child_process";
import { EXT_TO_LANGUAGE_ID } from "@/core/file-icons/constants";
import { fileExtensions, fileNames } from "@/core/file-icons/fileIcons";
import { folderNames } from "@/core/file-icons/folderIcons";
import { iconEngine } from "@/core/file-icons/iconEngine";
import iconSet from "@iconify-json/catppuccin/icons.json";
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  analyzeDist,
  chunkName,
  findDuplicatePackages,
  findDuplicatePackagesInDist,
  findViolations,
  packagesFromMap,
  parseHtmlAssets,
  staticImports,
  traceStartup,
} from "../../../../scripts/dist-graph.mjs";

const root = fileURLToPath(new URL("../../../..", import.meta.url));

describe("dist graph analyzer", () => {
  it("reads only static import edges, not dynamic ones", () => {
    const code = [
      'import{a as b}from"./one.js";import"./two.js";',
      'export{c}from"./three.js";export*from"./four.js";',
      'const lazy=()=>import("./lazy.js");',
      'import.meta.url;import x,{y}from"../up.js";',
      'const s="import {z} from \\"./string.js\\"";',
      'import{r}from"pkg";',
    ].join("\n");
    expect(staticImports(code).sort()).toEqual(
      ["../up.js", "./four.js", "./one.js", "./three.js", "./two.js"].sort(),
    );
  });

  it("collects entry scripts, modulepreloads and stylesheets from html", () => {
    const html = `<head>
      <script>var inline = 1</script>
      <script type="module" crossorigin src="/assets/main-AAAA1111.js"></script>
      <link rel="modulepreload" crossorigin href="/assets/react-BBBB2222.js">
      <link rel="stylesheet" crossorigin href="/assets/app-CCCC3333.css">
      <link rel="icon" href="/logo.png">
    </head>`;
    expect(parseHtmlAssets(html)).toEqual({
      scripts: ["/assets/main-AAAA1111.js"],
      preloads: ["/assets/react-BBBB2222.js"],
      styles: ["/assets/app-CCCC3333.css"],
    });
  });

  it("strips the content hash from chunk names", () => {
    expect(chunkName("assets/ai-sdk-shared-CAWduq6e.js")).toBe("ai-sdk-shared");
    expect(chunkName("assets/cm-lang-css-Bzp8a_YD.js")).toBe("cm-lang-css");
    expect(chunkName("assets/react-Cg0CyNNP.js")).toBe("react");
  });

  it("resolves npm packages through pnpm's nested node_modules", () => {
    const map = JSON.stringify({
      sources: [
        "../../node_modules/.pnpm/zod@4.4.3/node_modules/zod/v4/core.js",
        "../../node_modules/.pnpm/@ai-sdk+gateway@3/node_modules/@ai-sdk/gateway/dist/index.mjs",
        "../../src/main.tsx",
      ],
    });
    expect([...(packagesFromMap(map) ?? [])].sort()).toEqual([
      "@ai-sdk/gateway",
      "zod",
    ]);
    expect(packagesFromMap(null)).toBeNull();
  });

  it("reports a package bundled in more than one version", () => {
    const map = (...sources: string[]) => JSON.stringify({ sources });
    const pnpm = (dir: string, pkg: string) =>
      `../../node_modules/.pnpm/${dir}/node_modules/${pkg}/dist/index.js`;
    expect(
      findDuplicatePackages([
        map(
          pnpm(
            "@ai-sdk+provider-utils@4.0.30_zod@4.6.5",
            "@ai-sdk/provider-utils",
          ),
          pnpm("marked@17.0.6", "marked"),
          "../../src/main.tsx",
        ),
        map(
          pnpm(
            "@ai-sdk+provider-utils@4.0.36_zod@4.6.5",
            "@ai-sdk/provider-utils",
          ),
          pnpm("marked@17.0.6", "marked"),
          pnpm("zod@4.6.5", "zod"),
        ),
        null,
      ]),
    ).toEqual([
      { name: "@ai-sdk/provider-utils", versions: ["4.0.30", "4.0.36"] },
    ]);
    expect(findDuplicatePackages([])).toEqual([]);
  });

  it("keeps one @lezer/highlight version in the dependency graph", () => {
    const lock = readFileSync(join(root, "pnpm-lock.yaml"), "utf8");
    const versions = new Set(
      [...lock.matchAll(/^ {2}'@lezer\/highlight@([^']+)'/gm)].map(
        (match) => match[1],
      ),
    );
    expect([...versions]).toHaveLength(1);
  });

  it("follows transitive static imports and flags forbidden chunks with their importer", () => {
    // The shape of the original regression: react -> ai-sdk-shared -> ai-*.
    const files: Record<string, string> = {
      "index.html":
        '<script type="module" src="/assets/main-AAAA1111.js"></script>',
      "assets/main-AAAA1111.js": 'import"./react-BBBB2222.js";',
      "assets/react-BBBB2222.js": 'import{n}from"./ai-sdk-shared-CCCC3333.js";',
      "assets/ai-sdk-shared-CCCC3333.js":
        'import{z}from"./ai-anthropic-DDDD4444.js";',
      "assets/ai-anthropic-DDDD4444.js": "export const z=1;",
    };
    const trace = traceStartup(files["index.html"], (p) => files[p] ?? null);
    expect([...trace.files.keys()]).toHaveLength(4);
    expect(
      findViolations(trace).map((v) => [chunkName(v.file), v.via]),
    ).toEqual([
      ["ai-sdk-shared", "assets/react-BBBB2222.js"],
      ["ai-anthropic", "assets/ai-sdk-shared-CCCC3333.js"],
    ]);
  });

  it("catches heavy code hiding in an anonymous chunk, by signature and by sourcemap", () => {
    const files: Record<string, string> = {
      "index.html":
        '<script type="module" src="/assets/main-AAAA1111.js"></script>',
      "assets/main-AAAA1111.js":
        'import"./dist-BBBB2222.js";import"./esm-CCCC3333.js";',
      "assets/dist-BBBB2222.js": 'class E{};E.name="ZodError";',
      "assets/esm-CCCC3333.js": "export const x=1;",
      "assets/esm-CCCC3333.js.map": JSON.stringify({
        sources: [
          "../../node_modules/.pnpm/x/node_modules/@codemirror/state/a.js",
        ],
      }),
    };
    const trace = traceStartup(files["index.html"], (p) => files[p] ?? null);
    expect(findViolations(trace).map((v) => v.reason)).toEqual([
      'contains zod code ("ZodError")',
      'bundles package "@codemirror/state"',
    ]);
  });

  it("passes a clean graph and counts bytes once per chunk", () => {
    const files: Record<string, string> = {
      "index.html":
        '<script type="module" src="/assets/main-AAAA1111.js"></script><link rel="modulepreload" href="/assets/react-BBBB2222.js">',
      "assets/main-AAAA1111.js":
        'import"./react-BBBB2222.js";const l=()=>import("./ai-openai-EEEE5555.js");',
      "assets/react-BBBB2222.js": "export const r=1;",
    };
    const trace = traceStartup(files["index.html"], (p) => files[p] ?? null);
    expect(findViolations(trace)).toEqual([]);
    expect(trace.missing).toEqual([]);
    expect(trace.files.size).toBe(2);
  });
});

describe("built startup graph", () => {
  let outDir = "";

  beforeAll(() => {
    // Size Limit must treat the full build path literally, including glob characters.
    outDir = mkdtempSync(join(tmpdir(), "terax [dist] (équipe)-"));
    // Sourcemaps list every module inside each chunk, so the package check does
    // not depend on how a chunk happens to be named. Built into a temp dir:
    // the real dist/ is untouched.
    execFileSync(
      process.execPath,
      [
        join(root, "node_modules/vite/bin/vite.js"),
        "build",
        "--outDir",
        outDir,
        "--emptyOutDir",
        "--sourcemap",
        "hidden",
        "--logLevel",
        "error",
      ],
      {
        cwd: join(root, "web"),
        // TERAX_BENCH is explicitly off: a shipped build must not contain the app-lab driver.
        env: { ...process.env, NODE_ENV: "production", TERAX_BENCH: "" },
        stdio: "pipe",
        timeout: 240_000,
      },
    );
  }, 300_000);

  afterAll(() => {
    if (outDir) rmSync(outDir, { recursive: true, force: true });
  });

  for (const html of ["index.html", "settings.html"]) {
    it(`${html}: no AI SDK, zod, Streamdown, CodeMirror, Kobalte or icon-set code is preloaded`, () => {
      const result = analyzeDist(outDir, [html])[html];
      expect(result.trace.missing).toEqual([]);
      expect(result.trace.files.size).toBeGreaterThan(5);
      const menuChunks = readdirSync(join(outDir, "assets")).filter((name) =>
        /^menu-surface-.*\.js$/.test(name),
      );
      expect(menuChunks).toHaveLength(1);
      expect(result.trace.files.has(`assets/${menuChunks[0]}`)).toBe(false);
      expect(
        result.violations.map(
          (v) => `${v.file}: ${v.reason}${v.via ? ` (via ${v.via})` : ""}`,
        ),
      ).toEqual([]);
    });
  }

  it("emits Catppuccin SVG images separately without their bodies in JavaScript", () => {
    const assets = join(outDir, "assets");
    const directory = readdirSync(assets).find((file) =>
      /^file-icons-[a-f0-9]+$/.test(file),
    );
    expect(directory).toBeDefined();
    const images = join(assets, directory ?? "");
    const resolved = [
      ...Object.keys(fileNames).map(iconEngine.fileIconUrl),
      ...Object.keys({ ...fileExtensions, ...EXT_TO_LANGUAGE_ID }).map((ext) =>
        iconEngine.fileIconUrl(`test-icon-probe.${ext}`),
      ),
      ...Object.keys(folderNames).flatMap((name) => [
        iconEngine.folderIconUrl(name, false),
        iconEngine.folderIconUrl(name, true),
      ]),
      iconEngine.fileIconUrl("test-icon-fallback"),
      iconEngine.folderIconUrl("test-icon-fallback", false),
      iconEngine.folderIconUrl("test-icon-fallback", true),
    ];
    const expected = new Set(resolved.map((url) => url.split("/").at(-1)));
    expect(new Set(readdirSync(images))).toEqual(expected);
    for (const file of readdirSync(images)) {
      const name = file.slice(0, -4) as keyof typeof iconSet.icons;
      expect(readFileSync(join(images, file), "utf8")).toBe(
        `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">${iconSet.icons[name].body}</svg>`,
      );
    }
    const engine = readdirSync(assets).find((file) =>
      /^iconEngine-.+\.js$/.test(file),
    );
    expect(engine).toBeDefined();
    expect(readFileSync(join(assets, engine ?? ""), "utf8")).not.toContain(
      "<path",
    );
  });

  it("keeps the heavy stacks lazily loadable: they exist and are reached by dynamic import", () => {
    const assets = join(outDir, "assets");
    const chunks = readdirSync(assets).filter((f) => f.endsWith(".js"));
    const texts = new Map(
      chunks.map((f) => [f, readFileSync(join(assets, f), "utf8")]),
    );
    const startup = new Set(
      ["index.html", "settings.html"].flatMap((html) => [
        ...analyzeDist(outDir, [html])[html].trace.files.keys(),
      ]),
    );
    for (const stem of [
      "TextFilePane",
      "DiffPane",
      "panels",
      "markdown",
      "iconEngine",
      // Terminal code the primary chunk (size-limit) must not carry.
      "legacyComputing",
      "GhosttySearchEngine",
      "nativeSession",
      "GhosttyCoreRuntime",
    ]) {
      const file = chunks.find((f) => chunkName(f) === stem);
      expect(file, `${stem} chunk should be emitted`).toBeDefined();
      expect(startup.has(`assets/${file}`), `${stem} must not be startup`).toBe(
        false,
      );
      const referenced = [...texts].some(
        ([other, code]) => other !== file && code.includes(file as string),
      );
      expect(referenced, `${stem} must be referenced by a dynamic import`).toBe(
        true,
      );
    }
  });

  function traceChunks(stems: string[]) {
    const chunks = readdirSync(join(outDir, "assets")).filter((file) =>
      file.endsWith(".js"),
    );
    return traceStartup(
      chunks
        .filter((file) => stems.includes(chunkName(file)))
        .map((file) => `<script type="module" src="/assets/${file}"></script>`)
        .join(""),
      (file) => {
        const path = join(outDir, file);
        return existsSync(path) ? readFileSync(path, "utf8") : null;
      },
    );
  }

  const sourcesIn = (trace: ReturnType<typeof traceStartup>): string[] =>
    [...trace.files.keys()].flatMap((file) => {
      const map = join(outDir, `${file}.map`);
      return existsSync(map)
        ? JSON.parse(readFileSync(map, "utf8")).sources
        : [];
    });

  it("keeps the editable view and Vim out of both read-only diff viewers", () => {
    const file = sourcesIn(traceChunks(["TextFilePane"]));
    const editor = "/features/editor/CodeEditor.tsx";
    const merge = "/features/editor/MergeEditor.tsx";
    const vim = "/@replit/codemirror-vim/";
    expect(file.some((path) => path.endsWith(editor))).toBe(true);
    expect(file.some((path) => path.includes(vim))).toBe(true);
    expect(file.some((path) => path.endsWith(merge))).toBe(false);
    for (const [name, view] of [
      ["panels", "/features/git-diff/GitDiffPane.tsx"],
      ["DiffPane", "/features/editor/DiffPane.tsx"],
    ] as const) {
      const sources = sourcesIn(traceChunks([name]));
      expect(
        sources.some((path) => path.endsWith(view)),
        name,
      ).toBe(true);
      expect(
        sources.some((path) => path.endsWith(merge)),
        name,
      ).toBe(true);
      expect(
        sources.filter((path) => path.endsWith(editor) || path.includes(vim)),
        name,
      ).toEqual([]);
    }
  });

  it("keeps terminal search and both model backends independently loadable", () => {
    const assets = join(outDir, "assets");
    const chunks = readdirSync(assets).filter((file) => file.endsWith(".js"));
    const native = chunks.find((file) => chunkName(file) === "nativeSession");
    const session = "ghosttySession";
    // A reverse import makes Vite list the session's entire preload graph at the search call site.
    const search = traceChunks(["GhosttySearchEngine"]);
    const searchChunks = [...search.files.keys()].map(chunkName);
    expect(searchChunks).toContain("GhosttySearchEngine");
    expect(searchChunks).not.toContain(session);
    const adapted = traceChunks([session, "GhosttyCoreRuntime"]);
    expect(adapted.files.has(`assets/${native}`)).toBe(false);

    const nativeTrace = traceChunks([session, "nativeSession"]);
    expect([...nativeTrace.files.keys()].map(chunkName)).not.toContain(
      "GhosttyCoreRuntime",
    );
    // A shared or renamed chunk can hide the WASM bridge even when its entry stays lazy.
    const wasmSources = (sources: string[]) =>
      sources.filter((file) =>
        /\/ghostty-core\/(?:lib\/)?adapted\/|\/AdaptedGhosttyTerminalModel\.ts$/.test(
          file,
        ),
      );
    expect(wasmSources(sourcesIn(adapted)).length).toBeGreaterThan(0);
    expect(wasmSources(sourcesIn(nativeTrace))).toEqual([]);
    for (const html of ["index.html", "settings.html"]) {
      expect(
        wasmSources(sourcesIn(analyzeDist(outDir, [html])[html].trace)),
      ).toEqual([]);
    }
    const sources: string[] = JSON.parse(
      readFileSync(join(assets, `${native}.map`), "utf8"),
    ).sources;
    for (const module of [
      "NativeTerminalModel",
      "nativeFrame",
      "nativePtyOutput",
      "nativeTick",
    ]) {
      expect(sources.some((source) => source.endsWith(`/${module}.ts`))).toBe(
        true,
      );
    }
  });

  it("meets the checked-in budgets for both windows and terminal backends", () => {
    const output = execFileSync(
      process.execPath,
      [
        join(root, "node_modules/size-limit/bin.js"),
        "--config",
        "scripts/size-budget.mjs",
        "--json",
      ],
      {
        cwd: root,
        env: { ...process.env, TERAX_SIZE_DIST: outDir },
        encoding: "utf8",
        stdio: "pipe",
      },
    );
    const checks: { name: string; size: number }[] = JSON.parse(output);
    const budgets = JSON.parse(
      readFileSync(join(root, ".size-limit.json"), "utf8"),
    );
    expect(checks).toHaveLength(budgets.length);
    for (const check of checks) {
      expect(check.size, check.name).toBeGreaterThan(0);
    }
  });

  it("bundles one version of every npm package", () => {
    // A second copy is pure download and parse cost. Typical causes: an @ai-sdk
    // package pinning its own provider-utils, a library pinning an old marked.
    // Fix with `pnpm why <name>` and a pnpm override (pnpm-workspace.yaml).
    expect(findDuplicatePackagesInDist(outDir)).toEqual([]);
  });

  it("bundles one shared Lezer highlighter for parsers and themes", () => {
    const assets = join(outDir, "assets");
    const sources = new Set<string>();
    for (const file of readdirSync(assets).filter((f) =>
      f.endsWith(".js.map"),
    )) {
      const map = JSON.parse(readFileSync(join(assets, file), "utf8")) as {
        sources: string[];
      };
      for (const source of map.sources) {
        if (source.includes("/node_modules/@lezer/highlight/")) {
          sources.add(source);
        }
      }
    }
    expect([...sources]).toHaveLength(1);
  });

  it.each([
    ["missing", "", "TERAX_BENCH_IDENTIFIER"],
    ["product", "app.crynta.terax", "TERAX_BENCH_IDENTIFIER"],
  ])(
    "refuses an app-lab build with the %s identifier",
    (label, identifier, expected) => {
      const guarded = join(outDir, `guarded-${label}`);
      let stderr = "";
      // This launches Vite in a separate process; its startup time depends on CI load.
      try {
        execFileSync(
          process.execPath,
          [
            join(root, "node_modules/vite/bin/vite.js"),
            "build",
            "--outDir",
            guarded,
            "--logLevel",
            "error",
          ],
          {
            cwd: join(root, "web"),
            env: {
              ...process.env,
              NODE_ENV: "production",
              TERAX_BENCH: "1",
              TERAX_BENCH_IDENTIFIER: identifier,
            },
            stdio: "pipe",
            timeout: 30_000,
          },
        );
      } catch (error) {
        stderr = String((error as { stderr?: Buffer }).stderr ?? error);
      }
      expect(stderr).toContain(expected);
      expect(existsSync(guarded)).toBe(false);
    },
    35_000,
  );

  it("contains none of the app-lab benchmark driver (TERAX_BENCH is off)", () => {
    // The driver (src/bench) and its Tauri commands exist only in builds made with
    // TERAX_BENCH=1: `__TERAX_BENCH__` is the literal `false` otherwise, so its lazy import, the
    // chunks behind it and every bench-only string are removed before bundling.
    const markers = [
      "bench_config",
      "bench_window",
      "bench_exit",
      "__teraxBenchConfig",
      // The smoothness probe's seam (src/bench/smoothHooks.ts): product code reports to it
      // only behind __TERAX_BENCH__, and the lookup itself is gated too.
      "__teraxSmooth",
      "terax:bench:",
      "TERAX_BENCH",
      "__TERAX_BENCH__",
    ];
    const files = (dir: string): string[] =>
      readdirSync(dir, { withFileTypes: true }).flatMap((entry) =>
        entry.isDirectory()
          ? files(join(dir, entry.name))
          : [join(dir, entry.name)],
      );
    const emitted = files(outDir).filter((file) => !file.endsWith(".map"));
    expect(
      emitted
        .map((file) => file.slice(outDir.length))
        .filter(
          (file) =>
            /bench/i.test(file) &&
            !/^[/\\]assets[/\\]file-icons-[a-f0-9]+[/\\](?:benchmark|folder-benchmark(?:-open)?)\.svg$/.test(
              file,
            ),
        ),
    ).toEqual([]);
    const offenders = emitted
      .filter((file) => /\.(js|html|css)$/.test(file))
      .flatMap((file) => {
        const code = readFileSync(file, "utf8");
        return markers
          .filter((marker) => code.includes(marker))
          .map((marker) => `${file.slice(outDir.length)}: ${marker}`);
      });
    expect(offenders).toEqual([]);
  });
});
