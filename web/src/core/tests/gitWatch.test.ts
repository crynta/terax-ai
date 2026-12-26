import { notifyRepositoryChanged, requestFileRefresh } from "@/core/gitChanges";
import { observeRepositoryHead, watchRepository } from "@/core/gitWatch";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const commands = vi.hoisted(() => ({ gitWatch: vi.fn(), gitUnwatch: vi.fn() }));
const events = vi.hoisted(() => ({ listen: vi.fn() }));
vi.mock("@/core/commands", () => ({ commands }));
vi.mock("@tauri-apps/api/event", () => events);

const stop = vi.fn();
const info = { watching: true, repo: "canonical", truncated: false };

beforeEach(() => {
  vi.useFakeTimers();
  vi.resetAllMocks();
  events.listen.mockResolvedValue(stop);
  commands.gitWatch.mockResolvedValue(info);
  commands.gitUnwatch.mockResolvedValue(null);
});

afterEach(() => {
  vi.useRealTimers();
});

it.each(["canonical", "other"])(
  "keeps an early coverage loss for %s scoped to the watch key",
  async (repo) => {
    let resolve!: (value: typeof info) => void;
    commands.gitWatch.mockReturnValueOnce(
      new Promise<typeof info>((done) => {
        resolve = done;
      }),
    );
    const read = vi.fn();
    const release = watchRepository("/pending", null, read);
    try {
      await vi.advanceTimersByTimeAsync(0);
      events.listen.mock.calls[0][1]({
        payload: { repo, truncated: true, kinds: ["worktree"] },
      });
      resolve(info);
      await vi.advanceTimersByTimeAsync(0);
      expect(read).toHaveBeenCalledOnce();
      window.dispatchEvent(new Event("focus"));
      expect(read).toHaveBeenCalledTimes(repo === "canonical" ? 2 : 1);
    } finally {
      release();
    }
  },
);

it("shares one registration across diffs, routes by the native key and stops with the last reader", async () => {
  const secondDiff = vi.fn(),
    diff = vi.fn(),
    other = vi.fn();
  commands.gitWatch
    .mockResolvedValueOnce(info)
    .mockResolvedValueOnce({ ...info, repo: "another-key" });
  const a = watchRepository("/a/repo", null, secondDiff);
  const b = watchRepository("/a/repo", { kind: "local" }, diff);
  const c = watchRepository("/b/repo", null, other);
  await vi.advanceTimersByTimeAsync(100);
  expect(commands.gitWatch.mock.calls).toEqual([
    ["/a/repo", null],
    ["/b/repo", null],
  ]);
  const changed = events.listen.mock.calls[0][1];
  changed({ payload: { repo: "/a/repo" } });
  changed({ payload: { repo: "canonical" } });
  expect(diff).toHaveBeenCalledTimes(2);
  expect(secondDiff).toHaveBeenCalledTimes(2);
  expect(other).toHaveBeenCalledOnce();
  a();
  expect(commands.gitUnwatch).not.toHaveBeenCalled();
  b();
  expect(commands.gitUnwatch).toHaveBeenCalledExactlyOnceWith("canonical");
  c();
  changed({ payload: { repo: "canonical" } });
  notifyRepositoryChanged("/a/repo", null);
  window.dispatchEvent(new Event("focus"));
  await vi.advanceTimersByTimeAsync(60_000);
  expect(diff).toHaveBeenCalledTimes(2);
  expect(stop).toHaveBeenCalledTimes(2);
  expect(vi.getTimerCount()).toBe(0);
});

it("releases a listener that finishes opening after close without registering a watch", async () => {
  let finish!: () => void;
  events.listen.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = () => resolve(stop);
      }),
  );
  const read = vi.fn();
  const close = watchRepository("/repo", null, read);
  close();
  finish();
  await vi.advanceTimersByTimeAsync(1000);
  expect(stop).toHaveBeenCalledOnce();
  expect(commands.gitWatch).not.toHaveBeenCalled();
  expect(read).not.toHaveBeenCalled();
});

it("uses the native index event once and still accepts a manual refresh", async () => {
  const read = vi.fn();
  const close = watchRepository("/changes", null, read);
  try {
    await vi.advanceTimersByTimeAsync(100);
    notifyRepositoryChanged("/changes", null);
    const changed = events.listen.mock.calls[0][1];
    changed({ payload: { repo: "canonical", kinds: ["index"] } });
    expect(read).toHaveBeenCalledTimes(2);
    expect(read).toHaveBeenLastCalledWith(
      expect.arrayContaining(["index", "worktree"]),
    );
    notifyRepositoryChanged("/changes", null, "refresh");
    expect(read).toHaveBeenCalledTimes(3);
    changed({
      payload: { repo: "canonical", kinds: ["worktree"], truncated: true },
    });
    window.dispatchEvent(new Event("focus"));
    expect(read).toHaveBeenCalledTimes(5);
  } finally {
    close();
  }
});

it.each(["index", "refs"])(
  "keeps a pending head change through a native %s event or no notification",
  async (kind) => {
    const read = vi.fn();
    const close = watchRepository("/repo", null, read);
    try {
      await vi.advanceTimersByTimeAsync(100);
      read.mockClear();
      notifyRepositoryChanged("/repo", null, "head");
      notifyRepositoryChanged("/repo", null);
      expect(read).not.toHaveBeenCalled();
      events.listen.mock.calls[0][1]({
        payload: { repo: "canonical", kinds: [kind] },
      });
      await vi.advanceTimersByTimeAsync(500);
      expect(read).toHaveBeenCalledExactlyOnceWith(
        expect.arrayContaining(["index", "worktree", "head"]),
      );
      notifyRepositoryChanged("/repo", null, "head");
      await vi.advanceTimersByTimeAsync(500);
      expect(read).toHaveBeenLastCalledWith(expect.arrayContaining(["head"]));
      notifyRepositoryChanged("/repo", null);
      await vi.advanceTimersByTimeAsync(500);
      expect(read).toHaveBeenLastCalledWith(["index", "worktree"]);
      expect(read).toHaveBeenCalledTimes(3);
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      close();
    }
  },
);

it("only credits a native head change on the original complete checkout watch", async () => {
  const stop = watchRepository("/repo", null, vi.fn());
  await vi.advanceTimersByTimeAsync(100);
  const changed = events.listen.mock.calls[0][1];
  const observed = observeRepositoryHead("/repo", { kind: "local" });
  changed({ payload: { repo: "elsewhere", kinds: ["head"] } });
  changed({ payload: { repo: "canonical", kinds: ["refs"] } });
  expect(observed?.()).toBe(false);
  changed({ payload: { repo: "canonical", kinds: ["head"] } });
  expect(observed?.()).toBe(true);
  stop();
  const close = watchRepository("/repo", null, vi.fn());
  try {
    await vi.advanceTimersByTimeAsync(100);
    const current = observeRepositoryHead("/repo", null);
    const notify = events.listen.mock.calls[1][1];
    notify({ payload: { repo: "canonical", kinds: ["head"] } });
    expect(observed?.()).toBe(false);
    expect(current?.()).toBe(true);
    notify({
      payload: { repo: "canonical", kinds: ["worktree"], truncated: true },
    });
    expect(current?.()).toBe(false);
  } finally {
    close();
  }
});

it("waits for a partial watch and still reads a silent mutation at its deadline", async () => {
  commands.gitWatch.mockResolvedValueOnce({ ...info, truncated: true });
  const read = vi.fn();
  const close = watchRepository("/repo", null, read);
  try {
    await vi.advanceTimersByTimeAsync(100);
    read.mockClear();
    notifyRepositoryChanged("/repo", null, "head");
    await vi.advanceTimersByTimeAsync(349);
    expect(read).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(read).toHaveBeenCalledExactlyOnceWith(
      expect.arrayContaining(["head"]),
    );
    window.dispatchEvent(new Event("focus"));
    expect(read).toHaveBeenCalledTimes(2);
    expect(vi.getTimerCount()).toBe(0);
  } finally {
    close();
  }
});

it("coalesces a discard with its native event and cancels pending work on close", async () => {
  const read = vi.fn();
  const close = watchRepository("/repo", null, read);
  const discard = () => {
    requestFileRefresh("/repo", null, ["build/tracked.ts"]);
    notifyRepositoryChanged("/repo", null);
  };
  try {
    await vi.advanceTimersByTimeAsync(100);
    discard();
    await vi.advanceTimersByTimeAsync(230);
    events.listen.mock.calls[0][1]({
      payload: { repo: "canonical", kinds: ["worktree"] },
    });
    await vi.advanceTimersByTimeAsync(10_000);
    expect(read).toHaveBeenCalledTimes(2);
    discard();
  } finally {
    close();
  }
  await vi.advanceTimersByTimeAsync(10_000);
  expect(read).toHaveBeenCalledTimes(2);
  expect(vi.getTimerCount()).toBe(0);
});

it("does not postpone a mutation indefinitely or lose it to unrelated events", async () => {
  const read = vi.fn();
  const close = watchRepository("/repo", null, read);
  try {
    await vi.advanceTimersByTimeAsync(100);
    read.mockClear();
    const changed = events.listen.mock.calls[0][1];
    notifyRepositoryChanged("/repo", null);
    await vi.advanceTimersByTimeAsync(200);
    notifyRepositoryChanged("/repo", null);
    changed({ payload: { repo: "elsewhere", kinds: ["index"] } });
    changed({ payload: { repo: "canonical", kinds: ["refs"] } });
    await vi.advanceTimersByTimeAsync(200);
    expect(read).toHaveBeenCalledTimes(2);
    expect(read).toHaveBeenLastCalledWith(["index", "worktree"]);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(read).toHaveBeenCalledTimes(2);
    expect(vi.getTimerCount()).toBe(0);
  } finally {
    close();
  }
});

it("does not suppress the initial history read when a file changes during setup", async () => {
  commands.gitWatch.mockImplementationOnce(() => new Promise(() => {}));
  const history = vi.fn();
  const close = watchRepository("/repo", null, (kinds) => {
    if (!kinds || kinds.includes("head") || kinds.includes("refs")) history();
  });
  try {
    await vi.advanceTimersByTimeAsync(0);
    notifyRepositoryChanged("/repo", null);
    await vi.advanceTimersByTimeAsync(100);
    expect(history).toHaveBeenCalledOnce();
  } finally {
    close();
  }
});

it("routes an editor write only to the same WSL checkout", async () => {
  const env = { kind: "wsl", distro: "A" } as const;
  const read = vi.fn();
  const close = watchRepository("/work/repo", env, read);
  try {
    await vi.advanceTimersByTimeAsync(100);
    const saved = events.listen.mock.calls.find(
      ([event]) => event === "fs:file-written",
    )?.[1];
    expect(saved).toBeTypeOf("function");
    const send = (path: string, distro: string) =>
      saved({ payload: { path, workspace: { kind: "wsl", distro } } });
    send("/work/repo-old/a.txt", "A");
    send("/work/repo/a.txt", "B");
    expect(read).toHaveBeenCalledOnce();
    send("/work/repo/a.txt", "A");
    expect(read).toHaveBeenLastCalledWith(["worktree"]);
    expect(read).toHaveBeenCalledTimes(2);
  } finally {
    close();
  }
});

it("releases a pending shared registration exactly once, even when the path reopens", async () => {
  let finish!: () => void;
  commands.gitWatch.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = () => resolve({ ...info, repo: "old-key" });
      }),
  );
  const read = vi.fn();
  const a = watchRepository("/repo", null, () => read());
  const b = watchRepository("/repo", null, read);
  await vi.advanceTimersByTimeAsync(0);
  a();
  b();
  const c = watchRepository("/repo", null, read);
  finish();
  await vi.advanceTimersByTimeAsync(1000);
  expect(commands.gitUnwatch).toHaveBeenCalledExactlyOnceWith("old-key");
  expect(read).toHaveBeenCalledOnce();
  c();
  expect(commands.gitUnwatch.mock.calls).toEqual([["old-key"], ["canonical"]]);
});

it("routes explicit changes by distribution without pretending WSL has a native watch", async () => {
  const a = { kind: "wsl", distro: "Debian" } as const;
  const b = { kind: "wsl", distro: "Ubuntu" } as const;
  const one = vi.fn(),
    two = vi.fn();
  const closeA = watchRepository("/repo", a, one);
  const closeB = watchRepository("/repo", b, two);
  await vi.advanceTimersByTimeAsync(100);
  expect(commands.gitWatch).not.toHaveBeenCalled();
  expect(events.listen.mock.calls.map(([name]) => name)).toEqual([
    "fs:file-written",
    "fs:file-written",
  ]);
  notifyRepositoryChanged("/repo", null);
  notifyRepositoryChanged("/repo", a);
  window.dispatchEvent(new Event("focus"));
  expect(one).toHaveBeenCalledTimes(3);
  expect(two).toHaveBeenCalledTimes(2);
  closeA();
  closeB();
  expect(commands.gitUnwatch).not.toHaveBeenCalled();
  expect(stop).toHaveBeenCalledTimes(2);
});

it.each(["listen", "register"])(
  "keeps a bounded focus fallback on %s failure",
  async (failure) => {
    const read = vi.fn();
    (failure === "listen"
      ? events.listen
      : commands.gitWatch
    ).mockRejectedValueOnce(new Error("unavailable"));
    const close = watchRepository("/repo", null, read);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(read).toHaveBeenCalledOnce();
    window.dispatchEvent(new Event("focus"));
    expect(read).toHaveBeenCalledTimes(2);
    close();
    expect(commands.gitUnwatch).not.toHaveBeenCalled();
    expect(stop).toHaveBeenCalledTimes(failure === "listen" ? 0 : 1);
  },
);

it.each(["rejected", "unavailable"])(
  "catches up once when a slow registration is %s",
  async (failure) => {
    const read = vi.fn();
    commands.gitWatch.mockImplementationOnce(async () => {
      await new Promise((resolve) => setTimeout(resolve, 200));
      if (failure === "rejected") throw new Error("unavailable");
      return { ...info, watching: false };
    });
    const close = watchRepository("/slow", null, read);
    try {
      await vi.advanceTimersByTimeAsync(150);
      expect(read).toHaveBeenCalledOnce();
      await vi.advanceTimersByTimeAsync(60_000);
      expect(read).toHaveBeenCalledTimes(2);
      expect(stop).toHaveBeenCalledOnce();
      expect(commands.gitUnwatch).not.toHaveBeenCalled();
    } finally {
      close();
    }
  },
);

it("ignores a stale disposer after the checkout reopens", async () => {
  const first = watchRepository("/repeat", null, vi.fn());
  await vi.advanceTimersByTimeAsync(100);
  first();
  const close = watchRepository("/repeat", null, vi.fn());
  await vi.advanceTimersByTimeAsync(100);
  first();
  const last = watchRepository("/repeat", null, vi.fn());
  try {
    await vi.advanceTimersByTimeAsync(100);
    expect(commands.gitUnwatch).toHaveBeenCalledOnce();
    expect(commands.gitWatch).toHaveBeenCalledTimes(2);
  } finally {
    close();
    last();
  }
});
