import {
  ghosttySessionsForDiagnostics,
  hasGhosttySession,
  whenGhosttySessionReady,
} from "./ghostty/ghosttySession";

export { writeToGhosttySession } from "./ghostty/ghosttySession";
export {
  readTerminalClipboard,
  writeTerminalClipboard,
} from "./lib/terminalClipboard";

import { terminalDebugStats as stats } from "./terminalDiagnostics";

export function terminalDebugStats(...args: Parameters<typeof stats>) {
  const result = stats(...args);
  const live = new Map(
    Array.from(ghosttySessionsForDiagnostics(), (s) => [s.leafId, s] as const),
  );
  const backends = new Set<string>();
  const ghosttySessions = result.ghosttySessions.map((row) => {
    const session = live.get(row.leafId);
    if (!session?.model || !session.surface || session.pty?.id !== row.pty)
      return { ...row, origin: null };
    const renderer = session.surface.backend;
    backends.add(renderer);
    return {
      ...row,
      origin: {
        core: session.benchCore ?? null,
        renderer,
        nativeFailureMs: session.benchNativeFailureMs ?? null,
        rendererFallback: session.benchRendererFallback ?? null,
        rendererFallbackMs: session.benchRendererFallbackMs ?? null,
        modelReadyMs: session.startup.modelReadyMs,
        surfaceReadyMs: session.startup.surfaceReadyMs,
      },
    };
  });
  return { ...result, ghosttySessions, surfaceBackends: [...backends] };
}

export async function waitForBenchSession(leafId: number): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const deadline = Date.now() + 30_000;
  try {
    while (!hasGhosttySession(leafId) && Date.now() < deadline) {
      await new Promise<void>((resolve) => setTimeout(resolve, 10));
    }
    const ready = await Promise.race([
      whenGhosttySessionReady(leafId),
      new Promise<false>((resolve) => {
        timer = setTimeout(
          () => resolve(false),
          Math.max(0, deadline - Date.now()),
        );
      }),
    ]);
    if (!ready) throw new Error(`Terminal ${leafId} did not become ready`);
  } finally {
    clearTimeout(timer);
  }
}

export async function readBenchBuffer(
  leafId: number,
  maxLines: number,
): Promise<string | null> {
  const session = Array.from(ghosttySessionsForDiagnostics()).find(
    (item) => item.leafId === leafId,
  );
  if (!session?.model) return null;
  const { model } = session;
  if (!model.readTextAsync) return model.readText(maxLines);
  if (maxLines <= 300 || !model.readCellLinesAsync)
    return await model.readTextAsync(maxLines);

  // Duplicate-prompt probes scan retained scrollback, beyond the native tail reader's 300 lines.
  const end = model.scrollPosition().history + model.rows;
  const batch = Math.min(128, Math.max(1, Math.floor(32_768 / model.cols)));
  const lines: string[] = [];
  for (let first = Math.max(0, end - maxLines); first < end; first += batch) {
    const rows = await model.readCellLinesAsync(
      first,
      Math.min(end, first + batch) - 1,
    );
    if (session.model !== model) return null;
    for (const row of rows) lines.push(row.join("").trimEnd());
  }
  return lines.join("\n");
}
