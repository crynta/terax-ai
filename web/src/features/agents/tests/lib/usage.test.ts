import {
  contextText,
  effortName,
  type Limits,
  limitsOf,
  modelName,
  percent,
  resetText,
  startedAgain,
  tightest,
  windowName,
} from "@/features/agents/lib/usage";
import { expect, it } from "vitest";

it.each([
  ["claude-opus-5-6", "Opus 5.6"],
  ["claude-haiku-5-5-20260901", "Haiku 5.5"],
  ["claude-opus-5", "Opus 5"],
  ["claude-opus-5-6[1m]", "Opus 5.6"],
  ["gpt-6.3-astra", "GPT-6.3 Astra"],
  ["gpt-6.1-codex-mini", "GPT-6.1 Codex Mini"],
  ["my-local/model:7b", "my-local/model:7b"],
  [null, ""],
])("names the model %s", (id, name) => {
  expect(modelName(id)).toBe(name);
});

it("shows a share only when the size of the window is known", () => {
  expect(contextText({ tokens: 127_000, window: null })).toBe("127K");
  expect(contextText({ tokens: 308_000, window: 828_400 })).toBe("37%");
  expect(contextText({ tokens: 1_250_000, window: null })).toBe("1.3M");
  expect(percent({ tokens: 300, window: 200 })).toBe(100);
  expect(percent({ tokens: 300, window: null })).toBeUndefined();
  expect(contextText(undefined)).toBe("");
});

it("names limits and efforts in words", () => {
  expect([10080, 300, 60, 1440, 4320, 45].map(windowName)).toEqual([
    "Week",
    "5 hours",
    "Hour",
    "Day",
    "3 days",
    "45 minutes",
  ]);
  expect(["high", "xhigh", null].map(effortName)).toEqual([
    "High",
    "Extra high",
    "",
  ]);
});

it("says when a limit starts again, closer in words that fit", () => {
  const now = new Date(2026, 11, 23, 14, 0).getTime();
  const at = (day: number, hour: number, minute = 0) =>
    resetText(new Date(2026, 11, day, hour, minute).getTime(), now, "en-GB");
  expect(at(23, 14, 40)).toBe("in 40 minutes");
  expect(at(23, 22, 58)).toBe("at 22:58");
  expect(at(26, 22, 58)).toBe("Sat 22:58");
  expect(resetText(new Date(2027, 0, 2).getTime(), now, "en-GB")).toBe("2 Jan");
  expect(at(23, 13)).toBe("at 13:00");
  expect(at(22, 13)).toBe("Tue 13:00");
});

it("never counts a window that has started again and leads with the account's own limit", () => {
  const limits = (id: string, windows: Limits["windows"]): Limits => ({
    provider: "codex",
    id,
    at: 0,
    windows,
  });
  const all = [
    limits("codex_other", [{ minutes: 300, usedPercent: 99, resetsAt: 50 }]),
    limits("codex_mini", [{ minutes: 300, usedPercent: 10, resetsAt: 900 }]),
    limits("codex", [
      { minutes: 10080, usedPercent: 98, resetsAt: 900 },
      { minutes: 300, usedPercent: 20, resetsAt: null },
    ]),
  ];
  const mine = limitsOf(all, "codex");
  expect(mine[0].id).toBe("codex");
  expect(mine[0].windows.map(({ minutes }) => minutes)).toEqual([300, 10080]);
  expect(tightest(mine, 100)?.usedPercent).toBe(98);
  expect(tightest(mine, 40)?.usedPercent).toBe(99);
  expect(startedAgain(all[0].windows[0], 100)).toBe(true);
  expect(startedAgain(all[2].windows[1], 100)).toBe(false);
  expect(limitsOf(all, "claude")).toEqual([]);
  expect(limitsOf(undefined, "codex")).toEqual([]);
});
