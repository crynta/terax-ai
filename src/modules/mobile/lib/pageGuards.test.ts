import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";

type Option = {
  label: string;
  detail: string;
  number: number | null;
  checked: boolean | null;
  typed: boolean;
};
type Menu = { options: Option[]; selected: number };
type Guard = {
  key: string;
  sending: boolean;
  sentAt: number;
  keys?: string[];
  rids?: string[];
  done?: number;
  failed?: boolean;
  unconfirmed?: boolean;
  discarded?: boolean;
  at?: number;
  seq?: number;
};
type Held = { at: number; seq: number };
type Sent = boolean | { ok: boolean; code: string | null };
type Io = {
  send(name: string, rid: string): Promise<Sent>;
  now(): number;
  retryMs: number;
  newId(): string;
  idsSent(): number;
  retryOf?: Guard;
};
type ProofTicket = { id: number; generation: number };
type Proof = {
  shown(id: unknown, visible: boolean): ProofTicket | null;
  settle(
    ticket: ProofTicket | null,
    visible: boolean,
    onScreen: boolean,
    now: number,
  ): boolean;
  hidden(): void;
  reset(): void;
  echo(visible: boolean, now: number): number[] | null;
};
type PageAlert = {
  id: number;
  kind: string;
  title: string;
  body: string;
  leaf: number;
  agent: string | null;
};
type Inbox = {
  take(list: unknown): PageAlert[];
  dismiss(id: number): void;
  shown(): PageAlert[];
  showing(id: number): boolean;
};
type Unsent = Held & {
  rid: string;
  code?: string | null;
  leaf?: number;
  warned?: boolean;
};
type Ticket = { seq: number; kind: string };
type Helpers = {
  menuKey(asked: string, found: Menu): string;
  menuState(
    guard: Guard | undefined,
    key: string,
    now: number,
    retryMs: number,
    idsSent: number,
  ): "open" | "blocked" | "retry" | "unconfirmed";
  menuBlocked(
    guard: Guard | undefined,
    key: string,
    now: number,
    retryMs: number,
  ): boolean;
  answerMenu(
    guards: Map<number, Guard>,
    leaf: number,
    key: string,
    keys: string[],
    io: Io,
  ): Promise<"blocked" | "failed" | "sent">;
  guardReleased(
    guard: Guard | undefined,
    liveKey: string | null,
    now?: number,
    idsSent?: number,
  ): boolean;
  retryIdUsable(held: Held | null, now: number, idsSent: number): boolean;
  unsentOffer(
    unsent: Unsent | null,
    now: number,
    idsSent: number,
  ): "retry" | "resend";
  unsentEdit(unsent: Unsent, now: number, idsSent: number): "warn" | "edit";
  liveUnsent<T extends { leaf: number }>(unsent: T[], leaves: number[]): T[];
  discardAnswer(
    guards: Map<number, Guard>,
    leaf: number,
    guard: Guard | undefined,
  ): boolean;
  alertOnScreen(
    showing: boolean,
    layerHidden: boolean,
    covered: boolean,
  ): boolean;
  storedNotify(raw: string | null): boolean;
  recheckDelay(tries: number): number;
  renewDue(
    notify: unknown,
    pending: boolean,
    last: number,
    now: number,
    gap: number,
  ): boolean;
  nextHandshakeCounter(last: number, now: number): number;
  handOverSubscription<T>(io: {
    current(): Promise<T>;
    send(subscription: T): Promise<{ gone?: boolean } | null>;
    drop(subscription: T): Promise<unknown>;
    fresh(): Promise<T>;
  }): Promise<T>;
  menuKeyOf(text: string): string | null;
  alertProof(): Proof;
  alertInbox(): Inbox;
  macReplies(): {
    begin(kind: "status" | "action"): Ticket;
    settle(ticket: Ticket, ok: boolean): boolean;
  };
  sessionKeys(sessions: unknown[]): string[];
  sessionTasks(session: unknown): {
    subagents: number;
    subagentNames: string[];
    subagentList: {
      description: string;
      type: string;
      model: string;
      activity: string;
    }[];
    shells: number;
    shellList: { description: string; command: string; server: boolean }[];
  } | null;
  pairingPlan(
    hasCode: boolean,
    hasDevice: boolean,
    session: "open" | "unpaired" | "unreachable" | null,
  ): string;
};

// The phone page's own file, run as the browser runs it: a plain script on the global object.
function load(): Helpers {
  const source = readFileSync(
    new URL(
      "../../../../src-tauri/src/modules/mobile/page/screen.js",
      import.meta.url,
    ),
    "utf8",
  );
  const sandbox: { TeraxScreen?: Helpers } = {};
  runInNewContext(source, sandbox);
  if (!sandbox.TeraxScreen) throw new Error("screen.js did not load");
  return sandbox.TeraxScreen;
}

const page = load();
const RETRY = 8000;

const option = (label: string, checked: boolean | null = null): Option => ({
  label,
  detail: "",
  number: 1,
  checked,
  typed: false,
});
const menu = (selected: number, ...options: Option[]): Menu => ({
  options,
  selected,
});

/** A key sender whose sends finish only when the test lets them; records each key and its id. */
function gate() {
  const sent: string[] = [];
  const ids: string[] = [];
  const waiting: ((outcome: Sent) => void)[] = [];
  return {
    sent,
    ids,
    send(name: string, rid: string) {
      sent.push(name);
      ids.push(rid);
      return new Promise<Sent>((resolve) => waiting.push(resolve));
    },
    async release(outcome: Sent = true) {
      waiting.shift()?.(outcome);
      await new Promise((resolve) => setTimeout(resolve, 0));
    },
  };
}

/** Fresh ids as the page makes them, counted. */
function idSource() {
  let made = 0;
  return {
    newId: () => {
      made += 1;
      return `id${made}`;
    },
    idsSent: () => made,
  };
}

describe("menuKey", () => {
  it("ignores the pointer but not the question, labels or ticks", () => {
    const a = menu(0, option("Yes"), option("No"));
    expect(page.menuKey("Proceed?", a)).toBe(
      page.menuKey("Proceed?", menu(1, option("Yes"), option("No"))),
    );
    expect(page.menuKey("Proceed?", a)).not.toBe(page.menuKey("Delete?", a));
    expect(page.menuKey("", menu(0, option("Linux", false)))).not.toBe(
      page.menuKey("", menu(0, option("Linux", true))),
    );
  });
});

describe("menuBlocked", () => {
  it("holds any menu of the terminal while keys go out", () => {
    expect(
      page.menuBlocked(
        { key: "a", sending: true, sentAt: 0 },
        "other",
        1e9,
        RETRY,
      ),
    ).toBe(true);
  });

  it("holds the same menu from its last key, not from the tap", () => {
    const guard = { key: "a", sending: false, sentAt: 20_000 };
    expect(page.menuBlocked(guard, "a", 20_000 + RETRY - 1, RETRY)).toBe(true);
    expect(page.menuBlocked(guard, "a", 20_000 + RETRY, RETRY)).toBe(false);
    expect(page.menuBlocked(guard, "b", 20_001, RETRY)).toBe(false);
    expect(page.menuBlocked(undefined, "a", 0, RETRY)).toBe(false);
  });
});

describe("answerMenu", () => {
  it("never lets a second answer interleave with one still being sent", async () => {
    const guards = new Map<number, Guard>();
    const link = gate();
    let now = 1000;
    const io = {
      send: link.send,
      now: () => now,
      retryMs: RETRY,
      ...idSource(),
    };
    const first = page.answerMenu(
      guards,
      7,
      "m",
      ["down", "down", "enter"],
      io,
    );
    expect(await page.answerMenu(guards, 7, "m", ["down", "enter"], io)).toBe(
      "blocked",
    );
    // A different menu on the same terminal waits too: the keys would land in the wrong place.
    expect(await page.answerMenu(guards, 7, "n", ["enter"], io)).toBe(
      "blocked",
    );
    await link.release();
    await link.release();
    // A slow link: the guard runs from the last key, so it outlives the tap by far.
    now = 1000 + RETRY * 3;
    await link.release();
    expect(await first).toBe("sent");
    expect(link.sent).toEqual(["down", "down", "enter"]);
    expect(guards.get(7)).toMatchObject({
      key: "m",
      sending: false,
      sentAt: now,
    });
    expect(await page.answerMenu(guards, 7, "m", ["enter"], io)).toBe(
      "blocked",
    );
    now += RETRY;
    const again = page.answerMenu(guards, 7, "m", ["enter"], io);
    await link.release();
    expect(await again).toBe("sent");
  });

  it("leaves other terminals free", async () => {
    const guards = new Map<number, Guard>();
    const link = gate();
    const io = {
      send: link.send,
      now: () => 0,
      retryMs: RETRY,
      ...idSource(),
    };
    void page.answerMenu(guards, 1, "m", ["enter"], io);
    const other = page.answerMenu(guards, 2, "m", ["enter"], io);
    await link.release();
    await link.release();
    expect(await other).toBe("sent");
  });

  it("holds a failed answer and retries the same keys under the same ids", async () => {
    const guards = new Map<number, Guard>();
    const link = gate();
    const io = {
      send: link.send,
      now: () => 0,
      retryMs: RETRY,
      ...idSource(),
    };
    const run = page.answerMenu(guards, 3, "m", ["down", "down", "enter"], io);
    await link.release(true);
    // A slow window: Terax answered 504 though it may still run the key later.
    await link.release({ ok: false, code: null });
    expect(await run).toBe("failed");
    expect(link.sent).toEqual(["down", "down"]);
    expect(page.menuState(guards.get(3), "m", 0, RETRY, 3)).toBe("retry");
    expect(
      page.menuBlocked(guards.get(3), "m", 1e9, RETRY),
      "no new answer from a screen that may be stale",
    ).toBe(true);

    // The tap is retried with a selection read from the old screen: those keys are ignored.
    const retry = page.answerMenu(guards, 3, "m", ["up", "enter"], io);
    await link.release(true);
    await link.release(true);
    expect(await retry).toBe("sent");
    expect(link.sent).toEqual(["down", "down", "down", "enter"]);
    expect(link.ids).toEqual(["id1", "id2", "id2", "id3"]);
  });

  it("keeps a failed answer when sending a key throws", async () => {
    const guards = new Map<number, Guard>();
    const io = {
      send: async (): Promise<boolean> => {
        throw new Error("link gone");
      },
      now: () => 0,
      retryMs: RETRY,
      ...idSource(),
    };
    expect(await page.answerMenu(guards, 1, "m", ["down"], io)).toBe("failed");
    expect(guards.get(1)).toMatchObject({ failed: true, done: 0 });
    expect(
      await page.answerMenu(guards, 1, "other", ["enter"], io),
      "another menu on that terminal waits for a live screen",
    ).toBe("blocked");
  });

  it("offers no retry once Terax could not confirm a key", async () => {
    const guards = new Map<number, Guard>();
    const link = gate();
    const io = {
      send: link.send,
      now: () => 0,
      retryMs: RETRY,
      ...idSource(),
    };
    const run = page.answerMenu(guards, 2, "m", ["enter"], io);
    await link.release({ ok: false, code: "unconfirmed" });
    expect(await run).toBe("failed");
    expect(page.menuState(guards.get(2), "m", 0, RETRY, 1)).toBe("unconfirmed");
    expect(await page.answerMenu(guards, 2, "m", ["enter"], io)).toBe(
      "blocked",
    );
  });

  it("stops reusing ids Terax may have forgotten", async () => {
    const guards = new Map<number, Guard>();
    const link = gate();
    let made = 0;
    const io = {
      send: link.send,
      now: () => 0,
      retryMs: RETRY,
      newId: () => `id${++made}`,
      idsSent: () => made,
    };
    const run = page.answerMenu(guards, 4, "m", ["enter"], io);
    await link.release(false);
    await run;
    made += 600;
    expect(page.menuState(guards.get(4), "m", 0, RETRY, made)).toBe(
      "unconfirmed",
    );
  });

  it("moves to the free-text row without confirming it", async () => {
    const guards = new Map<number, Guard>();
    const sent: string[] = [];
    const io = {
      send: async (name: string) => {
        sent.push(name);
        return true;
      },
      now: () => 0,
      retryMs: RETRY,
      ...idSource(),
    };
    await page.answerMenu(guards, 4, "m", ["down", "down"], io);
    expect(sent).toEqual(["down", "down"]);
    // Nothing was answered: the menu stays open for the text typed next.
    expect(guards.has(4)).toBe(false);
    expect(page.menuState(guards.get(4), "m", 1, RETRY, 2)).toBe("open");
  });
});

describe("held answers", () => {
  async function failedAnswer(guards: Map<number, Guard>, io: Io) {
    const link = gate();
    const run = page.answerMenu(guards, 5, "m", ["down", "enter"], {
      ...io,
      send: link.send,
    });
    await link.release(true);
    await link.release({ ok: false, code: null });
    expect(await run).toBe("failed");
    return guards.get(5) as Guard;
  }

  it("does nothing for a Retry whose answer was released or replaced", async () => {
    const guards = new Map<number, Guard>();
    const io = {
      send: async () => true,
      now: () => 0,
      retryMs: RETRY,
      ...idSource(),
    };
    const held = await failedAnswer(guards, io);
    guards.delete(5);
    expect(
      await page.answerMenu(guards, 5, "m", [], { ...io, retryOf: held }),
      "the menu was answered at the Mac meanwhile",
    ).toBe("blocked");
    expect(guards.has(5), "nothing new is held, the menu stays offered").toBe(
      false,
    );

    const newer = await failedAnswer(guards, io);
    expect(newer).not.toBe(held);
    expect(
      await page.answerMenu(guards, 5, "m", [], { ...io, retryOf: held }),
    ).toBe("blocked");
    expect(newer).toMatchObject({ failed: true, done: 1 });
    expect(
      await page.answerMenu(guards, 5, "m", [], { ...io, retryOf: newer }),
      "the Retry of the answer held now still resends it",
    ).toBe("sent");
  });

  it("an answer with no keys never starts", async () => {
    const guards = new Map<number, Guard>();
    const io = {
      send: async () => true,
      now: () => 0,
      retryMs: RETRY,
      ...idSource(),
    };
    expect(await page.answerMenu(guards, 9, "m", [], io)).toBe("blocked");
    expect(guards.has(9)).toBe(false);
  });

  it("a discarded answer waits for a live screen like an unconfirmed one", async () => {
    const guards = new Map<number, Guard>();
    const io = {
      send: async () => true,
      now: () => 0,
      retryMs: RETRY,
      ...idSource(),
    };
    const held = await failedAnswer(guards, io);
    expect(page.discardAnswer(guards, 5, undefined)).toBe(false);
    expect(page.discardAnswer(guards, 5, held)).toBe(true);
    expect(held).toMatchObject({ unconfirmed: true, discarded: true });
    expect(page.menuState(held, "m", 0, RETRY, 2)).toBe("unconfirmed");
    expect(
      await page.answerMenu(guards, 5, "m", [], { ...io, retryOf: held }),
      "its Retry is gone",
    ).toBe("blocked");
    expect(page.guardReleased(held, "m", 1_000, 2), "same menu, too soon").toBe(
      false,
    );
    expect(page.guardReleased(held, null, 1_000, 2), "the menu went").toBe(
      true,
    );
    guards.delete(5);
    expect(page.discardAnswer(guards, 5, held), "released already").toBe(false);
  });
});

describe("guardReleased", () => {
  const failed: Guard = {
    key: "q\n-Yes\n-No",
    sending: false,
    sentAt: 0,
    failed: true,
    unconfirmed: true,
    at: 1000,
    seq: 1,
  };

  it("frees a failed answer when the live screen shows its menu changed or gone", () => {
    expect(page.guardReleased(failed, null, 1001, 1)).toBe(true);
    expect(page.guardReleased(failed, "other", 1001, 1)).toBe(true);
    expect(page.guardReleased(failed, failed.key, 1001, 1)).toBe(false);
  });

  it("frees one that cannot be retried once its keys have surely settled", () => {
    expect(page.guardReleased(failed, failed.key, 1000 + 89_999, 1)).toBe(
      false,
    );
    expect(page.guardReleased(failed, failed.key, 1000 + 90_000, 1)).toBe(true);
    const retryable = { ...failed, unconfirmed: false };
    expect(
      page.guardReleased(retryable, retryable.key, 1000 + 90_000, 1),
      "a retry is still possible, so the user decides",
    ).toBe(false);
  });

  const sent: Guard = { key: "q\n-Yes\n-No", sending: false, sentAt: 1000 };

  it("frees an answered menu once the live screen shows no menu or another one", () => {
    expect(page.guardReleased(sent, null)).toBe(true);
    expect(page.guardReleased(sent, "other\n-A")).toBe(true);
  });

  it("keeps it while the screen still shows that menu or keys still go out", () => {
    expect(page.guardReleased(sent, sent.key)).toBe(false);
    expect(page.guardReleased({ ...sent, sending: true }, null)).toBe(false);
    expect(page.guardReleased(undefined, null)).toBe(false);
  });

  it("lets the same question asked again show at once after release", () => {
    const guards = new Map<number, Guard>([[1, sent]]);
    expect(page.menuBlocked(guards.get(1), sent.key, 2000, 8000)).toBe(true);
    if (page.guardReleased(guards.get(1), null)) guards.delete(1);
    expect(page.menuBlocked(guards.get(1), sent.key, 2001, 8000)).toBe(false);
  });
});

describe("retry ids", () => {
  const HOUR = 3_600_000;

  it("are reused only well inside what Terax remembers", () => {
    const held = { at: 0, seq: 10 };
    expect(page.retryIdUsable(held, 22 * HOUR, 10)).toBe(true);
    expect(page.retryIdUsable(held, 23 * HOUR, 10)).toBe(false);
    expect(page.retryIdUsable(held, 0, 10 + 511)).toBe(true);
    expect(page.retryIdUsable(held, 0, 10 + 512)).toBe(false);
    expect(page.retryIdUsable(null, 0, 0)).toBe(false);
  });

  it("make an unsent command a retry, or a new deliberate send", () => {
    const unsent = { at: 0, seq: 1, rid: "a".repeat(32), code: null };
    expect(page.unsentOffer(unsent, 1000, 2)).toBe("retry");
    expect(page.unsentOffer({ ...unsent, code: "sending" }, 1000, 2)).toBe(
      "retry",
    );
    expect(
      page.unsentOffer({ ...unsent, code: "unconfirmed" }, 1000, 2),
      "Terax could not tell whether it ran",
    ).toBe("resend");
    expect(page.unsentOffer(unsent, 23 * HOUR, 2)).toBe("resend");
    expect(page.unsentOffer(null, 0, 0)).toBe("resend");
  });

  it("warn once before an unconfirmed send becomes a new one", () => {
    const unsent: Unsent = { at: 0, seq: 1, rid: "a".repeat(32), code: null };
    expect(page.unsentEdit(unsent, 1000, 2)).toBe("warn");
    expect(unsent.warned).toBe(true);
    expect(page.unsentEdit(unsent, 1000, 2)).toBe("edit");
    const ran: Unsent = { ...unsent, warned: false, code: "unconfirmed" };
    expect(page.unsentEdit(ran, 1000, 2), "already shown as may have run").toBe(
      "edit",
    );
  });

  it("are dropped with their terminal", () => {
    const kept = page.liveUnsent(
      [
        { leaf: 1, text: "a" },
        { leaf: 2, text: "b" },
      ],
      [2, 3],
    );
    expect(kept).toEqual([{ leaf: 2, text: "b" }]);
  });
});

describe("alertOnScreen", () => {
  it("counts a banner only when nothing hides or covers it", () => {
    expect(page.alertOnScreen(true, false, false)).toBe(true);
    expect(page.alertOnScreen(false, false, false)).toBe(false);
    expect(page.alertOnScreen(true, true, false)).toBe(false);
    expect(page.alertOnScreen(true, false, true), "a sheet over it").toBe(
      false,
    );
  });
});

describe("storedNotify", () => {
  it("reads the switch another tab stored", () => {
    expect(page.storedNotify(JSON.stringify({ notify: true, view: "x" }))).toBe(
      true,
    );
    expect(page.storedNotify(JSON.stringify({ notify: false }))).toBe(false);
    expect(page.storedNotify(null)).toBe(false);
    expect(page.storedNotify("{")).toBe(false);
  });
});

describe("recheckDelay", () => {
  it("backs off from 30 s to at most 5 minutes and never stops", () => {
    expect(page.recheckDelay(0)).toBe(30_000);
    expect(page.recheckDelay(1)).toBe(60_000);
    expect(page.recheckDelay(3)).toBe(240_000);
    expect(page.recheckDelay(4)).toBe(300_000);
    expect(page.recheckDelay(1000)).toBe(300_000);
    expect(page.recheckDelay(-1)).toBe(30_000);
  });
});

describe("renewDue", () => {
  it("hands the subscription over again only with alerts on, none in flight, once a minute", () => {
    expect(page.renewDue(true, false, 0, 60_000, 60_000)).toBe(true);
    expect(page.renewDue(true, false, 1, 60_000, 60_000)).toBe(false);
    expect(page.renewDue(true, true, 0, 60_000, 60_000)).toBe(false);
    expect(page.renewDue(false, false, 0, 60_000, 60_000)).toBe(false);
  });
});

describe("handOverSubscription", () => {
  function io(goneFor: string[]) {
    const log: string[] = [];
    return {
      log,
      current: async () => "old",
      send: async (subscription: string) => {
        log.push(`send ${subscription}`);
        return goneFor.includes(subscription) ? { gone: true } : { ok: true };
      },
      drop: async (subscription: string) => log.push(`drop ${subscription}`),
      fresh: async () => "new",
    };
  }

  it("hands over the current subscription when Terax takes it", async () => {
    const flow = io([]);
    expect(await page.handOverSubscription(flow)).toBe("old");
    expect(flow.log).toEqual(["send old"]);
  });

  it("replaces one its push service dropped, then hands over the new one", async () => {
    const flow = io(["old"]);
    expect(await page.handOverSubscription(flow)).toBe("new");
    expect(flow.log).toEqual(["send old", "drop old", "send new"]);
  });

  it("says so when even the new one is refused", async () => {
    await expect(page.handOverSubscription(io(["old", "new"]))).rejects.toThrow(
      /notifications off and on/,
    );
  });
});

describe("menuKeyOf", () => {
  const screen = (pointer: number) =>
    [
      "Do you want to proceed?",
      `${pointer === 0 ? "\u276f" : " "} 1. Yes`,
      `${pointer === 1 ? "\u276f" : " "} 2. No`,
      "",
      "Enter to select",
    ].join("\n");

  it("reads a live screen's menu by question and labels, not the pointer", () => {
    const key = page.menuKeyOf(screen(0));
    expect(key).not.toBeNull();
    expect(page.menuKeyOf(screen(1))).toBe(key);
    expect(page.menuKeyOf("$ ls\nREADME.md")).toBeNull();
    expect(page.menuKeyOf("")).toBeNull();
  });

  it("frees an unconfirmed answer from a fresh screen of that terminal", () => {
    const key = page.menuKeyOf(screen(0)) ?? "";
    const guard: Guard = {
      key,
      sending: false,
      sentAt: 0,
      failed: true,
      unconfirmed: true,
      at: 0,
      seq: 1,
    };
    expect(
      page.guardReleased(guard, page.menuKeyOf(screen(1)), 30_000, 1),
    ).toBe(false);
    expect(
      page.guardReleased(guard, page.menuKeyOf(screen(1)), 91_000, 1),
    ).toBe(true);
    expect(page.guardReleased(guard, page.menuKeyOf("$ "), 30_000, 1)).toBe(
      true,
    );
  });
});

describe("alertInbox", () => {
  const alert = (id: number, extra: Record<string, unknown> = {}) => ({
    id,
    kind: "attention",
    title: `Claude needs your input ${id}`,
    body: "Bash: npm test",
    leaf: 4,
    agent: "claude",
    ...extra,
  });

  it("takes each alert once, newest first, and only well formed ones", () => {
    const inbox = page.alertInbox();
    expect(inbox.take(null)).toEqual([]);
    expect(inbox.take([alert(1), alert(2)]).map((a) => a.id)).toEqual([1, 2]);
    expect(inbox.take([alert(1), alert(2)]), "repeated on every reply").toEqual(
      [],
    );
    expect(
      inbox.take([
        alert(0),
        alert(3, { title: 5 }),
        alert(4, { leaf: -1 }),
        { id: "5" },
        null,
      ]),
    ).toEqual([]);
    expect(inbox.shown().map((a) => a.id)).toEqual([2, 1]);
    inbox.dismiss(2);
    expect(inbox.showing(2)).toBe(false);
    expect(inbox.take([alert(2)]), "a dismissed alert stays dismissed").toEqual(
      [],
    );
  });

  it("shows at most three; older ones leave the screen and are not proved", () => {
    const inbox = page.alertInbox();
    inbox.take([alert(1), alert(2), alert(3), alert(4)]);
    expect(inbox.shown().map((a) => a.id)).toEqual([4, 3, 2]);
    expect(inbox.showing(1)).toBe(false);
  });
});

describe("alertProof", () => {
  it("proves only the alert that stayed on screen while visible, by its id", () => {
    const proof = page.alertProof();
    expect(proof.shown(7, false), "a hidden page proves nothing").toBe(null);
    expect(proof.shown("7", true)).toBe(null);
    const ticket = proof.shown(7, true);
    expect(proof.echo(true, 0), "not before the dwell").toBe(null);
    expect(proof.settle(ticket, true, false, 0), "dismissed meanwhile").toBe(
      false,
    );
    expect(proof.settle(ticket, false, true, 0), "hidden meanwhile").toBe(
      false,
    );
    expect(proof.settle(ticket, true, true, 1_000)).toBe(true);
    expect(proof.echo(true, 1_000)).toEqual([7]);
    expect(proof.echo(false, 1_000), "a hidden page sends nothing").toBe(null);
    expect(proof.shown(7, true), "an id only once").toBe(null);
    expect(proof.echo(true, 31_000), "kept only while Terax can use it").toBe(
      null,
    );
  });

  it("drops a ticket when the page was hidden or reconnected before the dwell ended", () => {
    const proof = page.alertProof();
    const hiddenMeanwhile = proof.shown(4, true);
    proof.hidden();
    expect(proof.settle(hiddenMeanwhile, true, true, 0)).toBe(false);
    const beforeReset = proof.shown(5, true);
    proof.reset();
    expect(proof.settle(beforeReset, true, true, 0)).toBe(false);
    expect(proof.echo(true, 0)).toBe(null);
  });

  it("runs one dwell per alert at a time, and starts again after a cover or a failed one", () => {
    const proof = page.alertProof();
    const first = proof.shown(8, true);
    expect(proof.shown(8, true), "its dwell is running").toBe(null);
    expect(proof.settle(first, true, false, 0), "covered at the end").toBe(
      false,
    );
    const again = proof.shown(8, true);
    expect(again, "it may try again once seen again").not.toBe(null);
    proof.hidden();
    const after = proof.shown(8, true);
    expect(proof.settle(again, true, true, 0), "a sheet opened meanwhile").toBe(
      false,
    );
    expect(proof.settle(after, true, true, 0)).toBe(true);
  });

  it("keeps a bounded number of proofs", () => {
    const proof = page.alertProof();
    for (let id = 1; id <= 20; id += 1) {
      proof.settle(proof.shown(id, true), true, true, 0);
    }
    const sent = proof.echo(true, 0) ?? [];
    expect(sent).toHaveLength(16);
    expect(sent[sent.length - 1]).toBe(20);
  });
});

describe("nextHandshakeCounter", () => {
  it("always grows, and follows the clock so a lost counter still moves on", () => {
    expect(page.nextHandshakeCounter(0, 5000)).toBe(5000);
    expect(page.nextHandshakeCounter(9000, 5000)).toBe(9001);
    expect(page.nextHandshakeCounter(Number.NaN, 0)).toBe(1);
  });
});

describe("macReplies", () => {
  it("drops a status asked before an action ended", () => {
    const gate = page.macReplies();
    const status = gate.begin("status");
    const action = gate.begin("action");
    expect(gate.settle(action, true)).toBe(true);
    expect(gate.settle(status, true)).toBe(false);
  });

  it("drops a status that lands while an action is on its way", () => {
    const gate = page.macReplies();
    const action = gate.begin("action");
    const during = gate.begin("status");
    expect(gate.settle(during, true)).toBe(false);
    gate.settle(action, true);
    expect(gate.settle(gate.begin("status"), true)).toBe(true);
  });

  it("keeps statuses in order and still applies after a failed action", () => {
    const gate = page.macReplies();
    const older = gate.begin("status");
    const newer = gate.begin("status");
    expect(gate.settle(newer, true)).toBe(true);
    expect(gate.settle(older, true)).toBe(false);
    const action = gate.begin("action");
    expect(gate.settle(action, false)).toBe(false);
    const after = gate.begin("status");
    expect(gate.settle(after, false)).toBe(false);
    expect(gate.settle(gate.begin("status"), true)).toBe(true);
  });
});

describe("sessionKeys", () => {
  const a = { agent: "claude", app: "iTerm", project: "api", name: "fix" };
  const b = { agent: "cursor", project: "web", name: "ui" };

  it("keeps each key on its session when MenuTools reorders them", () => {
    const [ka, kb] = page.sessionKeys([a, b]);
    expect(page.sessionKeys([b, a])).toEqual([kb, ka]);
    expect(ka).not.toBe(kb);
  });

  it("tells apart sessions that look the same, and survives odd rows", () => {
    const keys = page.sessionKeys([a, { ...a }, null, { name: 3 }]);
    expect(new Set(keys).size).toBe(4);
  });
});

describe("sessionTasks", () => {
  it("turns MenuTools' subagents and shells into the lists the cards read", () => {
    const tasks = page.sessionTasks({
      subagents: [
        {
          description: "A1: search",
          type: "general-purpose",
          model: "Opus 5.5",
          background: true,
          activity: "Grep  x",
        },
        { description: "", type: "Explore" },
      ],
      subagentCount: 4,
      shells: [
        { command: "pnpm dev", program: "node", ports: [5173], server: true },
        { command: "pnpm test", program: "node", ports: [], server: false },
      ],
      shellCount: 2,
    });
    expect(tasks?.subagents).toBe(4);
    expect(tasks?.subagentNames).toEqual(["A1: search", "Explore"]);
    expect(tasks?.subagentList[0]).toEqual({
      description: "A1: search",
      type: "general-purpose",
      model: "Opus 5.5",
      activity: "Grep  x",
    });
    expect(tasks?.shells).toBe(2);
    expect(tasks?.shellList).toEqual([
      { description: "Server · :5173", command: "pnpm dev", server: true },
      { description: "node", command: "pnpm test", server: false },
    ]);
  });

  it("is null for a session with nothing running, an older MenuTools, or junk", () => {
    expect(page.sessionTasks({ name: "fix", state: "running" })).toBeNull();
    expect(page.sessionTasks({ subagents: [], subagentCount: 0 })).toBeNull();
    expect(page.sessionTasks(null)).toBeNull();
    expect(page.sessionTasks("x")).toBeNull();
  });

  it("drops malformed entries and caps lists, text and ports", () => {
    const tasks = page.sessionTasks({
      subagents: [
        null,
        3,
        { description: 5 },
        ...Array.from({ length: 20 }, (_, i) => ({
          description: `t${i}${"x".repeat(300)}`,
        })),
      ],
      subagentCount: -2,
      shells: [
        { command: "" },
        {
          command: "srv",
          ports: [1, 2, 3, 4, 5, 70000, 1.5, "9"],
          server: "yes",
        },
      ],
      shellCount: 1.5,
    });
    expect(tasks?.subagents).toBe(12);
    expect(tasks?.subagentList).toHaveLength(12);
    expect(tasks?.subagentNames[0]).toHaveLength(160);
    expect(tasks?.shells).toBe(1);
    expect(tasks?.shellList).toEqual([
      { description: ":1 :2 :3 :4", command: "srv", server: false },
    ]);
  });
});

describe("pairingPlan", () => {
  it("pairs only when there is no working saved device", () => {
    expect(page.pairingPlan(false, true, null)).toBe("none");
    expect(page.pairingPlan(true, false, null)).toBe("pair");
    expect(page.pairingPlan(true, true, "unpaired")).toBe("pair");
    expect(page.pairingPlan(true, true, "open")).toBe("drop");
    expect(page.pairingPlan(true, true, "unreachable")).toBe("keep");
  });
});
