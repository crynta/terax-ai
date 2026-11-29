import { commands } from "@/core/commands";
import { convertFileSrc } from "@tauri-apps/api/core";
import {
  createSignal,
  createStore,
  getOwner,
  onCleanup,
  reconcile,
} from "solid-js";

type StateValue =
  | string
  | number
  | boolean
  | null
  | readonly StateValue[]
  | { readonly [key: string]: StateValue };

type TopicStore = Readonly<{ value?: StateValue }>;
type EntityPatch = {
  upsert: Record<string, StateValue>;
  remove: string[];
};
type StateFrame = { topic: string; rev: number } & (
  | { kind: "replace"; data: StateValue }
  | { kind: "entities"; data: EntityPatch }
);
type PollResponse = { rev: number; snapshot: boolean; frames: StateFrame[] };

interface StateTransport {
  open(): Promise<string>;
  subscribe(topic: string, token: string): Promise<void>;
  unsubscribe(topic: string, token: string): Promise<void>;
  poll(token: string, since: number): Promise<unknown>;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function isRevision(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}

// The transport parses JSON. Check the framing and patch metadata before applying any writes.
function decodePoll(body: unknown, since: number): PollResponse | undefined {
  if (
    !isRecord(body) ||
    !isRevision(body.rev) ||
    body.rev < since ||
    typeof body.snapshot !== "boolean" ||
    !Array.isArray(body.frames) ||
    (!body.snapshot && (since === 0 || body.rev !== since + body.frames.length))
  ) {
    return undefined;
  }

  const topics = new Set<string>();
  for (const [index, frame] of body.frames.entries()) {
    if (
      !isRecord(frame) ||
      typeof frame.topic !== "string" ||
      frame.rev !== (body.snapshot ? body.rev : since + index + 1) ||
      !Object.hasOwn(frame, "data")
    ) {
      return undefined;
    }
    if (body.snapshot) {
      if (frame.kind !== "replace" || topics.has(frame.topic)) return undefined;
      topics.add(frame.topic);
    }
    if (frame.kind === "replace") continue;
    if (
      frame.kind !== "entities" ||
      !isRecord(frame.data) ||
      !isRecord(frame.data.upsert) ||
      !Array.isArray(frame.data.remove) ||
      !frame.data.remove.every((id: unknown) => typeof id === "string")
    ) {
      return undefined;
    }
  }
  return body as PollResponse;
}

function createTopic() {
  const [store, setStore] = createStore<{ value?: StateValue }>({});
  return {
    count: 0,
    invalid: false,
    store,
    replace(value: StateValue | undefined) {
      setStore(reconcile({ value }));
    },
    patch({ upsert, remove }: EntityPatch) {
      setStore((draft) => {
        if (!isRecord(draft.value)) draft.value = {};
        const entities = draft.value as Record<string, StateValue>;
        // Solid forbids direct draft writes to this property.
        if (
          Object.hasOwn(upsert, "__proto__") ||
          remove.includes("__proto__")
        ) {
          const updated = { ...entities };
          for (const id of remove) delete updated[id];
          reconcile({ value: { ...updated, ...upsert } })(draft);
          return;
        }
        for (const id of remove) delete entities[id];
        for (const [id, value] of Object.entries(upsert)) entities[id] = value;
      });
    },
  };
}

class StreamExpired extends Error {}
class InvalidTopic extends Error {}

const retryDelay = () =>
  new Promise<void>((resolve) => setTimeout(resolve, 500));

export function createStateClient(transport: StateTransport) {
  const topics = new Map<string, ReturnType<typeof createTopic>>();
  const subscriptions = new Set<string>();
  let token: string | undefined;
  let sessionUsers = 0;
  const [sessionToken, setSessionToken] = createSignal<string>();
  async function open() {
    if (token === undefined) {
      token = await transport.open();
      setSessionToken(token);
    }
    return token;
  }
  let since = 0;
  let polling = false;
  let syncing = false;

  function expire() {
    token = undefined;
    setSessionToken(undefined);
    since = 0;
    subscriptions.clear();
  }

  async function poll() {
    if (polling) return;
    polling = true;
    try {
      while (token !== undefined && subscriptions.size > 0) {
        const activeToken = token;
        try {
          const body = await transport.poll(activeToken, since);
          if (token !== activeToken) continue;
          const response = decodePoll(body, since);
          if (!response) {
            if (since === 0) await retryDelay();
            since = 0;
            continue;
          }

          // Subscription changes may race a response. The server invalidates
          // that snapshot and wakes the next poll when it handles the change.
          const replaced = response.snapshot ? new Set<string>() : undefined;
          for (const frame of response.frames) {
            const topic = topics.get(frame.topic);
            if (!topic?.count) continue;
            if (frame.kind === "replace") {
              topic.replace(frame.data);
              replaced?.add(frame.topic);
            } else {
              topic.patch(frame.data);
            }
          }
          if (replaced) {
            for (const [name, topic] of topics) {
              if (topic.count > 0 && !replaced.has(name))
                topic.replace(undefined);
            }
          }
          since = response.rev;
        } catch (error) {
          if (token !== activeToken) continue;
          since = 0;
          if (error instanceof StreamExpired) expire();
          await retryDelay();
          if (token === undefined) void syncSubscriptions();
        }
      }
    } finally {
      polling = false;
    }
  }

  async function syncSubscriptions() {
    if (syncing) return;
    syncing = true;
    try {
      for (;;) {
        // Commands are serialized so a rapid unmount/remount cannot leave
        // the server unsubscribed while the client still has a consumer.
        let retry = false;
        if (sessionUsers && token === undefined) {
          try {
            await open();
          } catch {
            await retryDelay();
            continue;
          }
        }
        for (const [name, topic] of topics) {
          try {
            if (topic.count === 0 && subscriptions.has(name) && token) {
              await transport.unsubscribe(name, token);
              subscriptions.delete(name);
            }
            if (topic.count === 0) {
              topics.delete(name);
            } else if (!topic.invalid && !subscriptions.has(name)) {
              const activeToken = await open();
              if (topic.count === 0) continue;
              await transport.subscribe(name, activeToken);
              if (token === activeToken) subscriptions.add(name);
            }
          } catch (error) {
            if (error instanceof InvalidTopic) {
              topic.invalid = true;
            } else if (error instanceof StreamExpired) {
              expire();
              retry = true;
              break;
            } else {
              retry = true;
            }
          }
        }
        void poll();
        if (retry) {
          await retryDelay();
        } else if (
          (!sessionUsers || token !== undefined) &&
          [...topics].every(
            ([name, topic]) =>
              topic.count > 0 && (topic.invalid || subscriptions.has(name)),
          )
        ) {
          return;
        }
      }
    } finally {
      syncing = false;
    }
  }

  return {
    // Scoped native commands register their root or repository before the
    // client knows its topic names. Reopen them when this generation changes.
    useStateStreamToken() {
      if (!getOwner())
        throw new Error("useStateStreamToken requires a Solid owner");
      sessionUsers++;
      onCleanup(() => {
        sessionUsers--;
      });
      void syncSubscriptions();
      return sessionToken;
    },
    useTopic(name: string): TopicStore {
      if (!getOwner()) throw new Error("useTopic requires a Solid owner");
      let topic = topics.get(name);
      if (!topic) {
        topic = createTopic();
        topics.set(name, topic);
      }
      const entry = topic;
      entry.count++;
      onCleanup(() => {
        entry.count--;
        if (entry.count === 0) void syncSubscriptions();
      });
      if (entry.count === 1) void syncSubscriptions();
      return entry.store;
    },
  };
}

async function setSubscription(
  command: (topic: string, token: string) => Promise<unknown>,
  topic: string,
  token: string,
) {
  try {
    await command(topic, token);
  } catch (error) {
    if (error === "state stream is closed") throw new StreamExpired();
    if (error === "invalid state topic" || error === "unknown state topic")
      throw new InvalidTopic();
    throw error;
  }
}

// Each window's webview runs its own copy of this module.
export const { useTopic, useStateStreamToken } = createStateClient({
  open: commands.stateStreamOpen,
  subscribe: (topic, token) =>
    setSubscription(commands.stateSubscribe, topic, token),
  unsubscribe: (topic, token) =>
    setSubscription(commands.stateUnsubscribe, topic, token),
  async poll(token, since) {
    const response = await fetch(convertFileSrc("poll", "terax-state"), {
      method: "POST",
      body: JSON.stringify({ token, since }),
    });
    if (response.status === 403 || response.status === 410) {
      throw new StreamExpired();
    }
    if (!response.ok) throw new Error(`State poll failed: ${response.status}`);
    return response.json();
  },
});
