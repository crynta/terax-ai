import type { PtyNativeOutput } from "@/modules/terminal/lib/PtyOutputHub";

export function createNativePtyOutput(receiver: {
  receive(bytes: Uint8Array): boolean;
  reset(): void;
  requestTick(refresh: boolean): void;
}): PtyNativeOutput {
  let recovering = false;
  let malformed = 0;

  const recover = () => {
    recovering = true;
    receiver.requestTick(true);
  };

  return {
    recover,
    deliver(frame, cursor) {
      switch (frame.kind) {
        case "native-dirty":
          receiver.requestTick(recovering);
          return 0;
        case "native-reset":
          if (frame.offset < cursor.received) return 0;
          receiver.reset();
          recovering = false;
          cursor.received = frame.offset;
          cursor.target = frame.offset;
          cursor.sent = Math.max(cursor.sent, frame.offset);
          cursor.confirmed = Math.max(cursor.confirmed, frame.offset);
          return 0;
        case "native":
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
