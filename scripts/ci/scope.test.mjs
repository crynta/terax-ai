import assert from "node:assert/strict";
import { test } from "node:test";
import { AREAS, scope } from "./scope.mjs";

const needs = (...files) =>
  AREAS.filter((area) => scope(files)[area]).join(" ");

test("text and repository settings need no build", () => {
  assert.equal(
    needs(
      "README.md",
      "docs/readme/agents.png",
      "docs/architecture/two-process-model.md",
      ".github/ISSUE_TEMPLATE/bug_report.yml",
      ".github/dependabot.yml",
    ),
    "",
  );
});

test("each part runs its own checks", () => {
  assert.equal(needs("nix/sources.json"), "nix");
  assert.equal(needs(".github/workflows/release.yml"), "workflows");
  assert.equal(needs("web/src/features/tabs/TabBar.tsx"), "web terminal");
  assert.equal(needs("src-tauri/src/lib.rs"), "web rust");
  assert.equal(needs("README.md", "web/index.html"), "web terminal");
});

test("files that both sides read check both", () => {
  for (const file of [
    "web/src/core/bindings.ts",
    "web/src/core/pathPolicy.json",
    "packages/ghostty-core/adapted/ghostty-vt.wasm",
  ])
    assert.equal(needs(file), "web terminal rust", file);
});

test("the terminal core is compared with the one in the web", () => {
  for (const file of [
    "src-tauri/crates/terax-vt/src/lib.rs",
    "src-tauri/crates/terax-vt-sys/build.rs",
    "src-tauri/Cargo.lock",
    "scripts/provision-native-vt.py",
  ])
    assert.equal(needs(file), "web terminal rust", file);
});

test("text that is compiled into the app is code", () => {
  assert.equal(needs("src-tauri/crates/terax-ai/src/prompt.md"), "web rust");
  assert.equal(needs("web/src/features/chat/help.md"), "web terminal");
});

test("anything unknown and the checks themselves run everything", () => {
  const all = AREAS.join(" ");
  assert.equal(needs("something-new/file.txt"), all);
  assert.equal(needs("scripts/new-tool.mjs"), all);
  assert.equal(needs(".github/workflows/ci.yml"), all);
  assert.equal(needs("scripts/ci/scope.mjs"), all);
  assert.equal(needs("README.md", "something-new/file.txt"), all);
  assert.deepEqual(Object.values(scope()), AREAS.map(() => true));
});
