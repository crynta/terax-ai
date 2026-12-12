import { expect, it, vi } from "vitest";
import { readBenchBuffer, waitForBenchSession } from "../bench";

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
vi.mock("../terminalDiagnostics", () => ({}));
vi.mock("../lib/terminalClipboard", () => ({}));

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
