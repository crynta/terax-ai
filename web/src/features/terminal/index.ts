export { setTerminalPage } from "./lib/ptyPage";
export { terminalDiagnosticsEnabled } from "./terminalDiagnosticsEnabled";
export type { createTerminalFeature } from "./terminalFeature";

export const loadTerminalFeature = () => import("./terminalFeature");
export const loadTerminalDiagnostics = () => import("./terminalDiagnostics");
export const loadTerminalBench = () => import("./bench");
