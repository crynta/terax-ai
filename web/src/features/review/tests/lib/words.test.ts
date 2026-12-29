import { expect, it } from "vitest";
import {
  latestTurn,
  refusalText,
  type Turn,
  turnSentence,
} from "../../lib/words";

const at = (minute: number) => new Date(2026, 0, 5, 10, minute).getTime();
const turn = (extra: Partial<Turn> = {}): Turn => ({
  id: 1,
  agent: "claude",
  name: null,
  startedAt: at(2),
  endedAt: at(9),
  running: false,
  openEnded: false,
  files: 2,
  others: [],
  ...extra,
});

it("never gives one agent what two may have done", () => {
  expect(turnSentence(turn())).toMatch(
    /^Changed between .*10:02.* and .*10:09.*, while Claude worked\.$/,
  );
  expect(turnSentence(turn({ others: ["Run tests"] }))).toMatch(
    /Run tests was active here too, so some of this may be theirs\.$/,
  );
  expect(turnSentence(turn({ others: ["A", "B"], name: "Fix" }))).toMatch(
    /while Fix worked\. A and B were active/,
  );
});

it("says when the end of a turn was not seen", () => {
  expect(turnSentence(turn({ openEnded: true, endedAt: null }))).toContain(
    "did not see this turn end",
  );
});

it("shows the running turn before a later one that ended", () => {
  const running = turn({ id: 1, running: true, endedAt: null });
  expect(latestTurn([running, turn({ id: 2 })])).toBe(running);
  expect(latestTurn([turn({ id: 1 }), turn({ id: 2 })])?.id).toBe(2);
  expect(latestTurn([])).toBeUndefined();
});

it("names the files and agents that stand in the way", () => {
  expect(refusalText({ kind: "changed", paths: ["a", "b", "c", "d"] })).toBe(
    "Changed since you looked: a, b and 2 more. Nothing was undone.",
  );
  expect(refusalText({ kind: "agentsWorking", names: ["Claude"] })).toBe(
    "Claude works here right now. Wait or stop it first.",
  );
});
