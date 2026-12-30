// Decides which checks a change needs. CI and `pnpm check` both use it.
// A path that no rule knows runs everything, so a new folder is never skipped.
import { appendFileSync, readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

export const AREAS = ["workflows", "web", "terminal", "rust", "nix"];

const ALL = AREAS;
const WEB = ["web", "terminal"];
// Web tests read sources and fixtures of the backend.
const RUST = ["rust", "web"];

// The first match decides.
const RULES = [
  [/^\.github\/workflows\/ci\.yml$|^\.github\/actions\/|^scripts\/ci\//, ALL],
  [/^\.github\/workflows\//, ["workflows"]],
  [/^(\.github|\.vscode|docs)\/|^\.coderabbit\.yaml$|^\.gitignore$/, []],
  [/^[^/]+\.md$|^LICENSE$|^terax-icon\.png$/, []],
  [/^scripts\/.+\.md$/, []],

  [/^nix\/|^flake\.(nix|lock)$/, ["nix"]],

  // Both sides read these.
  [/^web\/src\/core\/(bindings\.ts|pathPolicy\.json)$/, [...RUST, ...WEB]],
  [/^web\/src\/core\/file-icons\//, [...RUST, ...WEB]],
  [/^packages\//, [...RUST, ...WEB]],
  [/^scripts\/vt-spike\//, [...RUST, ...WEB]],
  [/^src-tauri\/src\/modules\/pty\/scripts\//, [...RUST, "terminal"]],
  [/^src-tauri\/crates\/terax-vt(-sys)?\//, [...RUST, "terminal"]],
  [/^src-tauri\/Cargo\.(toml|lock)$/, [...RUST, "terminal"]],

  [
    /^scripts\/(provision-native-vt\.py|install-minisign-linux\.sh)$/,
    [...RUST, "terminal"],
  ],

  [/^src-tauri\//, RUST],

  [/^(web|public)\/|^scripts\/terminal-visual\//, WEB],
  [/^(package\.json|pnpm-lock\.yaml|pnpm-workspace\.yaml)$/, WEB],
  [/^(biome|knip|\.size-limit)\.json$/, ["web"]],
  [/^scripts\/(dist-graph|eager-graph|size-budget)\b/, ["web"]],
];

export function areasOf(path) {
  return RULES.find(([pattern]) => pattern.test(path))?.[1] ?? ALL;
}

/** Without a list of files, everything runs. */
export function scope(files) {
  const needed = new Set(files ? files.flatMap(areasOf) : ALL);
  return Object.fromEntries(AREAS.map((area) => [area, needed.has(area)]));
}

function main() {
  const list = process.argv[2];
  const files =
    list && readFileSync(list, "utf8").split("\0").filter(Boolean);
  const result = scope(files);
  const lines = Object.entries(result).map(([k, v]) => `${k}=${v}`);
  console.log(lines.join("\n"));
  if (process.env.GITHUB_OUTPUT)
    appendFileSync(process.env.GITHUB_OUTPUT, `${lines.join("\n")}\n`);
  if (process.env.GITHUB_STEP_SUMMARY) {
    const run = AREAS.filter((area) => result[area]).join(", ") || "nothing";
    const from = files ? `${files.length} changed files` : "a full run";
    appendFileSync(
      process.env.GITHUB_STEP_SUMMARY,
      `**Checks:** ${run} (${from})\n`,
    );
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) main();
