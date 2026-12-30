// `pnpm check`: runs the checks CI would run for what you changed.
// `pnpm check --all` runs them all, `--list` only names them.
import { execFileSync, spawnSync } from "node:child_process";
import { scope } from "./scope.mjs";

const args = process.argv.slice(2);
const git = (...rest) =>
  execFileSync("git", rest, { encoding: "utf8", maxBuffer: 1 << 28 });

function changedFiles() {
  const remotes = git("remote").split("\n");
  const remote = ["upstream", "origin"].find((name) => remotes.includes(name));
  const base = git("merge-base", "HEAD", `${remote ?? "origin"}/main`).trim();
  const listed = [
    git("diff", "--name-only", "--no-renames", "-z", base),
    git("ls-files", "--others", "--exclude-standard", "-z"),
  ];
  return listed.flatMap((text) => text.split("\0")).filter(Boolean);
}

const needed = scope(args.includes("--all") ? undefined : changedFiles());
const rust = { cwd: "src-tauri" };
const checks = [
  ["web", "pnpm lint"],
  ["web", "pnpm check-types"],
  ["web", "pnpm test"],
  ["web", "pnpm build"],
  ["web", "pnpm check:dist"],
  ["web", "pnpm size"],
  ["rust", "cargo clippy --all-targets --locked -- -D warnings", rust],
  ["rust", "cargo nextest run --locked", rust],
  ["workflows", "node --test scripts/ci/scope.test.mjs"],
].filter(([area]) => needed[area]);

if (!checks.length) console.log("Nothing to check for these changes.");
for (const [, command, options] of checks) {
  console.log(`\n› ${command}`);
  if (args.includes("--list")) continue;
  const { status } = spawnSync(command, {
    ...options,
    shell: true,
    stdio: "inherit",
  });
  if (status !== 0) {
    console.error(`\nFailed: ${command}`);
    process.exit(status || 1);
  }
}
