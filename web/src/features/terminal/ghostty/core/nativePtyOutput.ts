import type { PtyNativeOutput } from "@/features/terminal/lib/PtyOutputHub";

export function createNativePtyOutput(receiver: {
  receive(bytes: Uint8Array): boolean;
  reset(): void;
  requestTick(refresh: boolean): void;
}): PtyNativeOutput & { setPaneVisible(visible: boolean): void } {
  let recovering = false;
  let malformed = 0;
  let paneVisible = true;
  let awaitingVisibleReset = false;

  const recover = () => {
    recovering = true;
    if (paneVisible) receiver.requestTick(true);
  };

  return {
    recover,
    setPaneVisible(visible) {
      if (paneVisible === visible) return;
      paneVisible = visible;
      if (!visible) awaitingVisibleReset = true;
    },
    deliver(frame, cursor) {
      // Do not acknowledge old bytes after presentation was discarded. The
      // producer will replay any unacknowledged events in the full refresh.
      if (!paneVisible) return 0;
      switch (frame.kind) {
        case "native-dirty":
          receiver.requestTick(recovering || awaitingVisibleReset);
          return 0;
        case "native-reset":
          if (frame.offset < cursor.received) return 0;
          receiver.reset();
          recovering = false;
          awaitingVisibleReset = false;
          cursor.received = frame.offset;
          cursor.target = frame.offset;
          cursor.sent = Math.max(cursor.sent, frame.offset);
          cursor.confirmed = Math.max(cursor.confirmed, frame.offset);
          return 0;
        case "native":
          if (awaitingVisibleReset) return 0;
          if (recovering || frame.offset !== cursor.received) {
            recover();
            return 0;
          }
          try {
            if (receiver.receive(frame.bytes)) malformed = 0;
          } catch (error) {
            if (++malformed >= 2) throw error;
            recover();
            return 0;
          }
          cursor.received += frame.bytes.length;
          return frame.bytes.length;
      }
    },
  };
}
