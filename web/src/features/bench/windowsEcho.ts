import { installSmoothProbe, type SmoothSummary } from "./smoothProbe";
import type { BenchAppApi } from "./types";

export async function powerShellReply(
  app: BenchAppApi,
  leafId: number,
  index: number,
) {
  const command = `'TX-'+'${index}!'\r`;
  const marker = `TX-${index}!`;
  const inputMs = performance.now();
  if (!app.write(leafId, command)) throw new Error("PowerShell refused input");
  for (let bufferReads = 1; ; bufferReads++) {
    const text = await app.readBuffer(leafId, 100);
    const observedMs = performance.now();
    if (observedMs - inputMs > 10_000)
      throw new Error("PowerShell reply timed out");
    if (text?.split("\n").some((line) => line.trim() === marker))
      return { inputMs, observedMs, bufferReads };
    await new Promise<void>((resolve) => setTimeout(resolve, 1));
  }
}

function nextFrame() {
  return new Promise<void>((resolve, reject) => {
    const frame = requestAnimationFrame(() => {
      clearTimeout(timer);
      resolve();
    });
    const timer = setTimeout(() => {
      cancelAnimationFrame(frame);
      reject(new Error("No animation frame after the PowerShell reply"));
    }, 2000);
  });
}

function latency(values: number[]) {
  values.sort((a, b) => a - b);
  const n = values.length;
  return {
    n,
    p50: values[Math.floor(n * 0.5)],
    p95: values[Math.floor(n * 0.95)],
  };
}

export async function measureWindowsEcho(app: BenchAppApi, leafId: number) {
  const buffer: number[] = [];
  const raf: number[] = [];
  let bufferReads = 0;
  let smooth: SmoothSummary;
  const probe = installSmoothProbe();
  probe.start();
  try {
    for (let i = 1; i <= 30; i++) {
      const reply = await powerShellReply(app, leafId, i);
      buffer.push(reply.observedMs - reply.inputMs);
      bufferReads += reply.bufferReads;
      await nextFrame();
      raf.push(performance.now() - reply.inputMs);
    }
  } finally {
    smooth = probe.stop();
  }
  return {
    bufferMs: latency(buffer),
    nextRafMs: latency(raf),
    bufferReads,
    smooth,
  };
}
