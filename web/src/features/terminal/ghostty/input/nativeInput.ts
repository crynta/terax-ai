import type { KeyEvent } from "@terax/ghostty-core/protocol";

export type NativeInput =
  | ({ kind: "key"; fallback?: string } & KeyEvent)
  | { kind: "paste" | "submit"; text: string }
  | { kind: "focus"; focused: boolean }
  | { kind: "arrows"; up: boolean; times: number }
  | {
      kind: "mouse";
      button: number;
      col: number;
      row: number;
      release: boolean;
      modifiers: number;
      times: number;
    };
