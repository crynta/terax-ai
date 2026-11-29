import {
  createSignal,
  createStore,
  getOwner,
  onCleanup,
  reconcile,
} from "solid-js";
import {
  createTopicStream,
  isRecord,
  nativeStateTransport,
  type EntityPatch,
  type StateTransport,
  type StateValue,
} from "./stream";

function createTopic() {
  const [store, setStore] = createStore<{ value?: StateValue }>({});
  return {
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

export function createStateClient(transport: StateTransport) {
  const [sessionToken, setSessionToken] = createSignal<string>();
  const { retain, retainSession } = createTopicStream(
    transport,
    createTopic,
    setSessionToken,
  );
  return {
    // Scoped native commands register their root or repository before the
    // client knows its topic names. Reopen them when this generation changes.
    useStateStreamToken() {
      if (!getOwner())
        throw new Error("useStateStreamToken requires a Solid owner");
      onCleanup(retainSession());
      return sessionToken;
    },
    useTopic(name: string): Readonly<{ value?: StateValue }> {
      if (!getOwner()) throw new Error("useTopic requires a Solid owner");
      const { sink, release } = retain(name);
      onCleanup(release);
      return sink.store;
    },
  };
}

export const { useTopic, useStateStreamToken } =
  createStateClient(nativeStateTransport);
