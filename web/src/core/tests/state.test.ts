import { createStateClient, useTopic } from "@/core/state";
import { createRoot, flush, snapshot } from "solid-js";
import { expect, it, vi } from "vitest";

const commands = vi.hoisted(() => ({
  stateStreamOpen: vi.fn(),
  stateSubscribe: vi.fn(),
  stateUnsubscribe: vi.fn(),
}));

vi.mock("@/core/bindings", () => ({ commands }));
vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string, scheme: string) =>
    `${scheme}://localhost/${path}`,
}));

function fakeStream() {
  let pending: ((body: unknown) => void) | undefined;
  const transport = {
    open: vi.fn(async () => "token"),
    subscribe: vi.fn<(topic: string, token: string) => Promise<void>>(
      async () => {},
    ),
    unsubscribe: vi.fn<(topic: string, token: string) => Promise<void>>(
      async () => {},
    ),
    poll: vi.fn(
      (_token: string, _since: number) =>
        new Promise<unknown>((resolve, reject) => {
          if (pending) reject(new Error("overlapping polls"));
          else pending = resolve;
        }),
    ),
  };
  const { useTopic, useStateStreamToken } = createStateClient(transport);
  return {
    ...transport,
    session: () =>
      createRoot((dispose) => ({ token: useStateStreamToken(), dispose })),
    mount: (name: string) =>
      createRoot((dispose) => ({ store: useTopic(name), dispose })),
    async nextPoll(since: number, count: number) {
      await vi.waitFor(() => {
        expect(pending).toBeTypeOf("function");
        expect(transport.poll).toHaveBeenCalledTimes(count);
        expect(transport.poll).toHaveBeenLastCalledWith("token", since);
      });
      flush();
    },
    send(body: unknown) {
      if (!pending) throw new Error("no pending poll");
      const resolve = pending;
      pending = undefined;
      resolve(body);
    },
  };
}

it("applies all frames in order and holds only one poll", async () => {
  const stream = fakeStream();
  const { store, dispose } = stream.mount("agents");
  await stream.nextPoll(0, 1);
  stream.send({
    rev: 5,
    snapshot: true,
    frames: [{ topic: "agents", rev: 5, kind: "replace", data: { old: true } }],
  });
  await stream.nextPoll(5, 2);
  expect(snapshot(store)).toEqual({ value: { old: true } });

  stream.send({
    rev: 8,
    snapshot: false,
    frames: [
      { topic: "agents", rev: 6, kind: "replace", data: { a: 1 } },
      {
        topic: "agents",
        rev: 7,
        kind: "entities",
        data: { upsert: { a: 2, b: 3 }, remove: [] },
      },
      {
        topic: "agents",
        rev: 8,
        kind: "entities",
        data: { upsert: { c: 4 }, remove: ["b"] },
      },
    ],
  });
  await stream.nextPoll(8, 3);
  expect(snapshot(store)).toEqual({ value: { a: 2, c: 4 } });
  dispose();
  await vi.waitFor(() => expect(stream.unsubscribe).toHaveBeenCalledOnce());
  stream.send({ rev: 9, snapshot: true, frames: [] });
});

it("requests a snapshot on any revision gap or malformed frame", async () => {
  const stream = fakeStream();
  const { store, dispose } = stream.mount("settings");
  await stream.nextPoll(0, 1);
  stream.send({
    rev: 3,
    snapshot: true,
    frames: [{ topic: "settings", rev: 3, kind: "replace", data: "initial" }],
  });
  await stream.nextPoll(3, 2);
  stream.send({
    rev: 5,
    snapshot: false,
    frames: [
      { topic: "settings", rev: 4, kind: "replace", data: "partial" },
      { topic: "settings", rev: 6, kind: "replace", data: "gap" },
    ],
  });
  await stream.nextPoll(0, 3);
  expect(store.value).toBe("initial");

  stream.send({
    rev: 7,
    snapshot: true,
    frames: [{ topic: "settings", rev: 7, kind: "replace", data: "snapshot" }],
  });
  await stream.nextPoll(7, 4);
  expect(store.value).toBe("snapshot");
  stream.send({
    rev: 8,
    snapshot: false,
    frames: [{ topic: "settings", rev: 8, kind: "entities", data: [] }],
  });
  await stream.nextPoll(0, 5);
  expect(store.value).toBe("snapshot");
  dispose();
  await vi.waitFor(() => expect(stream.unsubscribe).toHaveBeenCalledOnce());
  stream.send({ rev: 9, snapshot: true, frames: [] });
});

it("subscribes once and unsubscribes when the last owner is disposed", async () => {
  const stream = fakeStream();
  const first = stream.mount("workspace");
  const second = stream.mount("workspace");
  expect(first.store).toBe(second.store);
  await stream.nextPoll(0, 1);
  expect(stream.open).toHaveBeenCalledOnce();
  expect(stream.subscribe).toHaveBeenCalledExactlyOnceWith(
    "workspace",
    "token",
  );

  first.dispose();
  expect(stream.unsubscribe).not.toHaveBeenCalled();
  second.dispose();
  await vi.waitFor(() =>
    expect(stream.unsubscribe).toHaveBeenCalledExactlyOnceWith(
      "workspace",
      "token",
    ),
  );
  stream.send({ rev: 2, snapshot: true, frames: [] });
  await Promise.resolve();
  expect(stream.poll).toHaveBeenCalledOnce();

  const remounted = stream.mount("workspace");
  await stream.nextPoll(2, 2);
  expect(stream.subscribe).toHaveBeenCalledTimes(2);
  expect(stream.open).toHaveBeenCalledOnce();
  remounted.dispose();
  await vi.waitFor(() => expect(stream.unsubscribe).toHaveBeenCalledTimes(2));
  stream.send({ rev: 3, snapshot: true, frames: [] });
});

it("stores arbitrary entity ids as data and applies removals before upserts", async () => {
  const stream = fakeStream();
  const { store, dispose } = stream.mount("agents");
  await stream.nextPoll(0, 1);
  stream.send({
    rev: 2,
    snapshot: true,
    frames: [{ topic: "agents", rev: 2, kind: "replace", data: null }],
  });
  await stream.nextPoll(2, 2);
  stream.send({
    rev: 3,
    snapshot: false,
    frames: [
      {
        topic: "agents",
        rev: 3,
        kind: "entities",
        data: {
          upsert: { ["__proto__"]: { active: true }, constructor: 1 },
          remove: ["constructor"],
        },
      },
    ],
  });
  await stream.nextPoll(3, 3);
  expect(
    Object.getOwnPropertyDescriptor(store.value, "__proto__")?.value,
  ).toEqual({
    active: true,
  });
  expect(store.value).toHaveProperty("constructor", 1);
  stream.send({
    rev: 4,
    snapshot: false,
    frames: [
      {
        topic: "agents",
        rev: 4,
        kind: "entities",
        data: { upsert: {}, remove: ["__proto__", "constructor"] },
      },
    ],
  });
  await stream.nextPoll(4, 4);
  expect(Object.keys(store.value ?? {})).toEqual([]);
  dispose();
  await vi.waitFor(() => expect(stream.unsubscribe).toHaveBeenCalledOnce());
  stream.send({ rev: 5, snapshot: true, frames: [] });
});

it("reopens and resubscribes when the native stream closes while idle", async () => {
  commands.stateStreamOpen
    .mockResolvedValueOnce("first")
    .mockResolvedValueOnce("second");
  commands.stateSubscribe
    .mockResolvedValueOnce(undefined)
    .mockRejectedValueOnce("state stream is closed")
    .mockResolvedValueOnce(undefined);
  commands.stateUnsubscribe.mockResolvedValue(undefined);

  const stream = fakeStream();
  const fetchPoll = vi.fn((_url: string, init: RequestInit) => {
    const { token, since } = JSON.parse(String(init.body));
    return stream.poll(token, since).then((body) => Response.json(body));
  });
  vi.stubGlobal("fetch", fetchPoll);
  try {
    const first = createRoot((dispose) => ({
      store: useTopic("settings"),
      dispose,
    }));
    await vi.waitFor(() => expect(fetchPoll).toHaveBeenCalledOnce());
    first.dispose();
    await vi.waitFor(() =>
      expect(commands.stateUnsubscribe).toHaveBeenCalledExactlyOnceWith(
        "settings",
        "first",
      ),
    );
    stream.send({ rev: 2, snapshot: true, frames: [] });
    await vi.waitFor(() => expect(fetchPoll).toHaveBeenCalledOnce());

    const second = createRoot((dispose) => ({
      store: useTopic("settings"),
      dispose,
    }));
    await vi.waitFor(() => expect(fetchPoll).toHaveBeenCalledTimes(2));
    expect(commands.stateSubscribe.mock.calls).toEqual([
      ["settings", "first"],
      ["settings", "first"],
      ["settings", "second"],
    ]);
    expect(stream.poll).toHaveBeenLastCalledWith("second", 0);
    second.dispose();
    await vi.waitFor(() =>
      expect(commands.stateUnsubscribe).toHaveBeenCalledTimes(2),
    );
    stream.send({ rev: 2, snapshot: true, frames: [] });
  } finally {
    vi.unstubAllGlobals();
  }
});

it("starts healthy subscriptions while another topic is rejected", async () => {
  const stream = fakeStream();
  stream.subscribe.mockRejectedValueOnce(new Error("subscription rejected"));
  const rejected = stream.mount("rejected");
  const healthy = stream.mount("workspace");
  await stream.nextPoll(0, 1);
  stream.send({
    rev: 2,
    snapshot: true,
    frames: [{ topic: "workspace", rev: 2, kind: "replace", data: "ready" }],
  });
  await stream.nextPoll(2, 2);
  expect(healthy.store.value).toBe("ready");
  rejected.dispose();
  healthy.dispose();
  await vi.waitFor(() =>
    expect(stream.unsubscribe).toHaveBeenCalledExactlyOnceWith(
      "workspace",
      "token",
    ),
  );
  stream.send({ rev: 3, snapshot: true, frames: [] });
});

it("opens scoped registrations on the same session as the first topic", async () => {
  const stream = fakeStream();
  const registration = stream.session();
  await vi.waitFor(() => {
    flush();
    expect(registration.token()).toBe("token");
  });
  expect(stream.poll).not.toHaveBeenCalled();
  const files = stream.mount("git:r1:files");
  await stream.nextPoll(0, 1);
  expect(stream.open).toHaveBeenCalledOnce();
  expect(stream.subscribe).toHaveBeenCalledExactlyOnceWith(
    "git:r1:files",
    registration.token(),
  );
  files.dispose();
  registration.dispose();
  await vi.waitFor(() => expect(stream.unsubscribe).toHaveBeenCalledOnce());
  stream.send({ rev: 1, snapshot: true, frames: [] });
});

it("retries an SCM subscription while its registration is pending", async () => {
  commands.stateStreamOpen.mockClear().mockResolvedValue("scm-token");
  let registered = false;
  commands.stateSubscribe
    .mockClear()
    .mockRejectedValueOnce("state stream is closed")
    .mockImplementation(() =>
      registered ? Promise.resolve() : Promise.reject("unknown state topic"),
    );
  commands.stateUnsubscribe.mockClear().mockResolvedValue(undefined);

  const stream = fakeStream();
  const fetchPoll = vi.fn((_url: string, init: RequestInit) => {
    const { token, since } = JSON.parse(String(init.body));
    return stream.poll(token, since).then((body) => Response.json(body));
  });
  vi.stubGlobal("fetch", fetchPoll);
  const view = createRoot((dispose) => ({
    store: useTopic("git:r1:files"),
    dispose,
  }));
  try {
    await vi.waitFor(() =>
      expect(commands.stateSubscribe).toHaveBeenCalledTimes(2),
    );
    expect(fetchPoll).not.toHaveBeenCalled();
    registered = true;
    await vi.waitFor(() => expect(fetchPoll).toHaveBeenCalledOnce());
    expect(commands.stateSubscribe).toHaveBeenLastCalledWith(
      "git:r1:files",
      "scm-token",
    );
    stream.send({
      rev: 2,
      snapshot: true,
      frames: [
        { topic: "git:r1:files", rev: 2, kind: "replace", data: { file: "M" } },
      ],
    });
    await vi.waitFor(() => {
      flush();
      expect(snapshot(view.store)).toEqual({ value: { file: "M" } });
    });
    view.dispose();
    await vi.waitFor(() =>
      expect(commands.stateUnsubscribe).toHaveBeenCalled(),
    );
    stream.send({ rev: 2, snapshot: true, frames: [] });
  } finally {
    view.dispose();
    vi.unstubAllGlobals();
  }
});
