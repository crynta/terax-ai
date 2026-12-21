import { convertFileSrc } from "@tauri-apps/api/core";
import { commands } from "./bindings";

export type StateValue =
  | string
  | number
  | boolean
  | null
  | readonly StateValue[]
  | { readonly [key: string]: StateValue };

export type EntityPatch = {
  upsert: Record<string, StateValue>;
  remove: string[];
};
type StateFrame = { topic: string; rev: number } & (
  | { kind: "replace"; data: StateValue }
  | { kind: "entities"; data: EntityPatch }
);
type PollResponse = { rev: number; snapshot: boolean; frames: StateFrame[] };

export interface StateTransport {
  open(): Promise<string>;
  subscribe(topic: string, token: string): Promise<void>;
  unsubscribe(topic: string, token: string): Promise<void>;
  poll(token: string, since: number): Promise<unknown>;
}

export function isRecord(value: unknown): value is Record<string, unknown> {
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
      // biome-ignore lint/suspicious/noPrototypeBuiltins: The webview client targets ES2020.
      !Object.prototype.hasOwnProperty.call(frame, "data")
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

class StreamExpired extends Error {}
class InvalidTopic extends Error {}

const retryDelay = () =>
  new Promise<void>((resolve) => setTimeout(resolve, 500));

interface Sink {
  replace(value: StateValue | undefined): void;
  patch(change: EntityPatch): void;
}

export function createTopicStream<T extends Sink>(
  transport: StateTransport,
  makeSink: (name: string) => T,
  onTokenChange?: (token: string | undefined) => void,
) {
  const topics = new Map<
    string,
    { sink: T; count: number; invalid: boolean }
  >();
  const subscriptions = new Set<string>();
  let token: string | undefined;
  let sessionUsers = 0;
  let since = 0;
  let polling = false;
  let syncing = false;

  async function open() {
    if (token === undefined) {
      token = await transport.open();
      onTokenChange?.(token);
    }
    return token;
  }

  function expire() {
    token = undefined;
    onTokenChange?.(undefined);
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
              topic.sink.replace(frame.data);
              replaced?.add(frame.topic);
            } else {
              topic.sink.patch(frame.data);
            }
          }
          if (replaced) {
            for (const [name, topic] of topics) {
              if (topic.count > 0 && !replaced.has(name))
                topic.sink.replace(undefined);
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
        if (
          token === undefined &&
          (sessionUsers > 0 ||
            [...topics.values()].some(
              (topic) => topic.count > 0 && !topic.invalid,
            ))
        ) {
          try {
            await open();
          } catch (error) {
            if (error instanceof StreamExpired) expire();
            await retryDelay();
            continue;
          }
        }
        const toUnsubscribe: [
          string,
          { sink: T; count: number; invalid: boolean },
        ][] = [];
        const toSubscribe: [
          string,
          { sink: T; count: number; invalid: boolean },
        ][] = [];
        for (const [name, topic] of topics) {
          if (topic.count === 0) {
            if (subscriptions.has(name) && token) {
              toUnsubscribe.push([name, topic]);
            } else {
              topics.delete(name);
            }
          } else if (!topic.invalid && !subscriptions.has(name)) {
            toSubscribe.push([name, topic]);
          }
        }
        if (toUnsubscribe.length > 0 && token) {
          const activeToken = token;
          await Promise.all(
            toUnsubscribe.map(async ([name, topic]) => {
              try {
                await transport.unsubscribe(name, activeToken);
                subscriptions.delete(name);
                if (topic.count === 0) topics.delete(name);
              } catch (error) {
                if (error instanceof InvalidTopic) {
                  topic.invalid = true;
                  if (topic.count === 0) topics.delete(name);
                } else if (error instanceof StreamExpired) {
                  expire();
                  retry = true;
                } else {
                  retry = true;
                }
              }
            }),
          );
        }
        if (!retry && toSubscribe.length > 0 && token !== undefined) {
          const activeToken = token;
          await Promise.all(
            toSubscribe.map(async ([name, topic]) => {
              if (topic.count === 0) return;
              try {
                await transport.subscribe(name, activeToken);
                if (token === activeToken) subscriptions.add(name);
              } catch (error) {
                if (error instanceof InvalidTopic) {
                  topic.invalid = true;
                } else if (error instanceof StreamExpired) {
                  expire();
                  retry = true;
                } else {
                  retry = true;
                }
              }
            }),
          );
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

  function retain(name: string) {
    let entry = topics.get(name);
    if (!entry) {
      entry = { sink: makeSink(name), count: 0, invalid: false };
      topics.set(name, entry);
    }
    const topic = entry;
    topic.count++;
    if (topic.count === 1) void syncSubscriptions();
    return {
      sink: topic.sink,
      release() {
        topic.count--;
        if (topic.count === 0) void syncSubscriptions();
      },
    };
  }

  function retainSession() {
    sessionUsers++;
    void syncSubscriptions();
    return () => {
      sessionUsers--;
    };
  }

  return { retain, retainSession };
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
    if (error === "invalid state topic") throw new InvalidTopic();
    throw error;
  }
}

// Each window's webview runs its own copy of this module.
export const nativeStateTransport: StateTransport = {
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
};
