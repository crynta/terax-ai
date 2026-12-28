import { readFileSync } from "node:fs";
import { expect, it } from "vitest";
import defaults from "../../../../../src-tauri/crates/terax-state/src/settings/tests/fixtures/defaults.json";
import { PAGES, SETTINGS, type SettingEntry } from "../catalog";
import { searchSettings } from "../search";

const entries = Object.entries(SETTINGS) as [string, SettingEntry][];

/** Stored, but never a choice on a page. */
const INTERNAL = [
  // Remembered by the status bar and the model menu.
  "lastWslDistro",
  "welcome",
  "favoriteModelIds",
  "recentModelIds",
  // Remembered by the agents list.
  "hiddenSessions",
  // Moved to customEndpoints.
  "openaiCompatibleBaseURL",
  "openaiCompatibleModelId",
  "openaiCompatibleContextLimit",
];

it("has a place for every stored setting", () => {
  const placed = new Set<string>(
    entries.flatMap(([id, { keys }]): readonly string[] => keys ?? [id]),
  );
  const lost = Object.keys(defaults).filter(
    (key) => !placed.has(key) && !INTERNAL.includes(key),
  );
  expect(lost).toEqual([]);
});

it("keeps interface text short and free of dashes", () => {
  for (const [id, { label, text }] of entries) {
    expect(label.length, id).toBeLessThan(42);
    expect(`${label}${text ?? ""}`, id).not.toMatch(/[—–]/);
  }
});

it.each([
  ["yolo", "workers.access"],
  ["dark mode", "theme"],
  ["beep", "agentNotificationSound"],
  ["mute", "agentNotificationSound"],
  ["wallpaper", "background"],
  ["api key", "models.providers"],
  ["telemetry", "privacy.network"],
  ["scrollback", "terminalScrollback"],
  ["update claude", "agent.claude"],
  ["model codex", "agent.codex"],
  ["trust hooks", "agent.codex"],
  ["terminal close", "confirmCloseRunningTerminal"],
  ["worktree", "projects.worktrees"],
  ["dotfiles", "showHidden"],
  ["zsh", "terminalShell"],
  ["hotkeys", "shortcuts"],
  ["startup", "autostart"],
  ["persona", "assistant.personas"],
  ["wsl", "defaultWorkspaceEnv"],
  ["font size", "terminalFontSize"],
  ["notificaton", "notifications"],
  ["cataputcin", undefined],
  ["scrolback", "terminalScrollback"],
])("finds %s", (typed, id) => {
  const found = searchSettings(typed)
    .slice(0, 3)
    .map((item) => item.id);
  if (id) expect(found).toContain(id);
  else expect(found).toEqual([]);
});

it("finds every row by its own name", () => {
  for (const [id, { label }] of entries)
    expect(
      searchSettings(label).map((item) => item.id),
      label,
    ).toContain(id);
  for (const page of Object.keys(PAGES))
    expect(searchSettings(PAGES[page as keyof typeof PAGES].label)[0].id).toBe(
      page,
    );
});

it("shows the worker limits the engine really has", () => {
  const policy = readFileSync(
    "src-tauri/crates/terax-orchestrator/src/policy.rs",
    "utf8",
  );
  for (const line of [
    "per_project: 8,",
    "overall: 16,",
    "depth: 2,",
    "hourly: 30,",
    "allow_full: false,",
    "fs: FsAccess::WorkspaceWrite,",
    "network: false,",
  ])
    expect(policy).toContain(line);
});
