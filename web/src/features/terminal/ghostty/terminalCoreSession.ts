import type { PtyHandlers } from "../lib/ptyBridge";
import type { GhosttyTerminalModelApi } from "./GhosttyTerminalModel";

export type TerminalCoreSession = {
  model: GhosttyTerminalModelApi;
  setPaneVisible?(visible: boolean): boolean;
  connectOutput?: PtyHandlers["native"];
  flushFit?(): void;
};
