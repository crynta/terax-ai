import {
  createTopicStream,
  nativeStateTransport,
  type StateValue,
} from "../../../web/src/core/stream";
import type { Theme } from "@/modules/theme/types";
import type { Preferences } from "./store";

type Topics = { settings: Preferences; "themes:custom": Theme[] };
type Listener = (value: StateValue) => void;

const { retain } = createTopicStream(nativeStateTransport, () => {
  const listeners = new Set<Listener>();
  let current: StateValue | undefined;
  return {
    listen(fn: Listener) {
      listeners.add(fn);
      if (current !== undefined) fn(current);
      return () => listeners.delete(fn);
    },
    replace(value: StateValue | undefined) {
      current = value;
      if (value !== undefined) {
        for (const fn of listeners) fn(value);
      }
    },
    patch() {
      throw new Error(
        "Settings and custom themes require a replacement snapshot",
      );
    },
  };
});

export function watchNativeTopic<K extends keyof Topics>(
  name: K,
  listener: (value: Topics[K]) => void,
): () => void {
  const { sink, release } = retain(name);
  const stop = sink.listen((value) => listener(value as Topics[K]));
  return () => {
    stop();
    release();
  };
}
