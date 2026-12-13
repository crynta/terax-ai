import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";

type Shown = {
  title: string;
  options: Record<string, unknown>;
  closed: boolean;
};
type Listener = (event: unknown) => void;

/** The phone page's service worker, run against a fake `self` that records notifications. */
function load() {
  const source = readFileSync(
    new URL(
      "../../../../src-tauri/src/modules/mobile/page/sw.js",
      import.meta.url,
    ),
    "utf8",
  );
  const listeners = new Map<string, Listener>();
  const shown: Shown[] = [];
  const self = {
    addEventListener: (type: string, listener: Listener) =>
      listeners.set(type, listener),
    registration: {
      // What the tray still holds, as the browser hands it to the worker.
      getNotifications: async () =>
        shown
          .filter((item) => !item.closed)
          .map((item) => ({
            tag: item.options.tag,
            data: item.options.data,
            close: () => {
              item.closed = true;
            },
          })),
      showNotification: async (
        title: string,
        options: Record<string, unknown>,
      ) => {
        shown.push({ title, options, closed: false });
      },
    },
    location: { origin: "https://example.trycloudflare.com" },
  };
  runInNewContext(source, { self, Date, URL, Number });
  async function push(alert: unknown) {
    let done: Promise<unknown> = Promise.resolve();
    listeners.get("push")?.({
      data: { json: () => alert },
      waitUntil: (promise: Promise<unknown>) => {
        done = promise;
      },
    });
    await done;
    return shown[shown.length - 1];
  }
  return { push, shown };
}

describe("service worker alerts", () => {
  it("rings for every alert and keeps only the newest per terminal and kind", async () => {
    const worker = load();
    const first = await worker.push({
      kind: "finished",
      title: "Claude finished",
      body: "Tests pass",
      leaf: 3,
    });
    const other = await worker.push({
      kind: "attention",
      title: "Claude needs your input",
      leaf: 3,
    });
    const second = await worker.push({
      kind: "finished",
      title: "Claude finished",
      body: "Pushed the branch",
      leaf: 3,
    });
    expect(second.options.renotify).toBe(true);
    expect(
      second.options.tag,
      "a replaced tag would be silent on iOS",
    ).not.toBe(first.options.tag);
    expect(String(second.options.tag)).toMatch(/^terax-3-finished-\d+-\d+$/);
    expect(first.closed, "the finish it supersedes leaves the tray").toBe(true);
    expect(other.closed, "another kind stays").toBe(false);
    expect(second.closed).toBe(false);
  });

  it("closes a notification left by the worker before it", async () => {
    const worker = load();
    const legacy: Shown = {
      title: "old",
      options: { tag: "terax-4-attention", data: { leaf: 4 } },
      closed: false,
    };
    worker.shown.push(legacy);
    await worker.push({ kind: "attention", title: "Again", leaf: 4 });
    expect(legacy.closed).toBe(true);
  });

  it("keeps a fresh tag for each alarm ring and names the unpaired alert", async () => {
    const worker = load();
    const ring = await worker.push({ kind: "alarm", title: "All done" });
    expect(String(ring.options.tag)).toMatch(/^terax-alarm-\d+-\d+$/);
    const again = await worker.push({ kind: "alarm", title: "All done" });
    expect(again.options.tag).not.toBe(ring.options.tag);
    expect(ring.closed).toBe(true);
    const unpaired = await worker.push({
      kind: "unpaired",
      title: "Terax unpaired this phone",
    });
    expect(String(unpaired.options.tag)).toMatch(/^terax-unpaired-/);
    expect(unpaired.options.renotify).toBe(true);
  });
});
