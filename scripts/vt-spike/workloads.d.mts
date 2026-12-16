export const COLS: number;
export const ROWS: number;
export const SCROLLBACK_LINES: number;
export const SCROLLBACK_BYTES: number;
export function packTicks(ticks: (string | Uint8Array)[]): Buffer;
export function workload(name: string, tickLimit?: number): string[];
