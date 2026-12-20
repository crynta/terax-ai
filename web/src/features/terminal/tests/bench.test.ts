import { expect, it, vi } from "vitest";
import {
  readBenchBuffer,
  terminalDebugStats,
  waitForBenchSession,
} from "../bench";

const {
  ghosttySessionsForDiagnostics,
  hasGhosttySession,
  whenGhosttySessionReady,
} = vi.hoisted(() => ({
  ghosttySessionsForDiagnostics: vi.fn(),
  hasGhosttySession: vi.fn(),
  whenGhosttySessionReady: vi.fn(),
}));

vi.mock("../ghostty/ghosttySession", () => ({
  ghosttySessionsForDiagnostics,
  hasGhosttySession,
  whenGhosttySessionReady,
}));
vi.mock("../terminalDiagnostics", () => ({
  terminalDebugStats: () => ({
    ghosttySessions: [
      { leafId: 2, pty: 7 },
      { leafId: 1, pty: 8 },
      { leafId: 3, pty: 9 },
    ],
  }),
}));
vi.mock("../lib/terminalClipboard", () => ({}));

it("joins the created model and installed surface to the live leaf and PTY", () => {
  const native = {
    leafId: 1,
    pty: { id: 8 },
    model: {},
    benchCore: "native",
    backend: "ghostty-webgpu",
    surface: { backend: "ghostty-webgl" },
    benchRendererFallback: "webgpu-attach",
    benchRendererFallbackMs: 9,
    startup: { modelReadyMs: 4, surfaceReadyMs: 6 },
  };
  ghosttySessionsForDiagnostics.mockReturnValue([
    native,
    {
      ...native,
      leafId: 2,
      pty: { id: 7 },
      benchCore: "adapted",
      benchNativeFailureMs: 2,
    },
    { ...native, leafId: 3, pty: { id: 99 } },
  ]);
  const result = terminalDebugStats("auto");
  expect(result.ghosttySessions[0].origin).toMatchObject({
    core: "adapted",
    nativeFailureMs: 2,
    renderer: "ghostty-webgl",
  });
  expect(result.ghosttySessions[1].origin).toEqual({
    core: "native",
    nativeFailureMs: null,
    renderer: "ghostty-webgl",
    rendererFallback: "webgpu-attach",
    rendererFallbackMs: 9,
    modelReadyMs: 4,
    surfaceReadyMs: 6,
  });
  expect(result.ghosttySessions[2].origin).toBeNull();
});

it("reads the native tail for readiness and walks retained rows for duplicate probes", async () => {
  const readTextAsync = vi.fn(async () => "Thinking");
  const readCellLinesAsync = vi.fn(async (first: number) => [
    [`row ${first} `, " "],
  ]);
  ghosttySessionsForDiagnostics.mockReturnValue([
    {
      leafId: 9,
      model: {
        cols: 300,
        rows: 30,
        scrollPosition: () => ({ history: 300 }),
        readTextAsync,
        readCellLinesAsync,
      },
    },
  ]);

  await expect(readBenchBuffer(9, 60)).resolves.toBe("Thinking");
  expect(readTextAsync).toHaveBeenCalledExactlyOnceWith(60);
  await expect(readBenchBuffer(9, 333)).resolves.toBe(
    "row 0\nrow 109\nrow 218\nrow 327",
  );
  expect(readCellLinesAsync.mock.calls).toEqual([
    [0, 108],
    [109, 217],
    [218, 326],
    [327, 329],
  ]);
});

it("reports a present session that failed initialization", async () => {
  hasGhosttySession.mockReturnValue(true);
  whenGhosttySessionReady.mockResolvedValue(false);

  await expect(waitForBenchSession(9)).rejects.toThrow(
    "Terminal 9 did not become ready",
  );
});
