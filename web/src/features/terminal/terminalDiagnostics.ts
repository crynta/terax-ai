import type { TerminalRenderer } from "@/core/commands";
import { terminalResizeInteractionActive } from "@/core/terminalResizeInteraction";
import {
  subscribeWindowPresentation,
  windowPresentationDiagnostics,
} from "@/core/windowPresentation";
import { invoke } from "@tauri-apps/api/core";
import { terminalRendererReport } from "./backend/selection";
import { adaptedCoreDiagnostics } from "./ghostty/adaptedCore";
import { webGpuTerminalRuntimeDiagnostics } from "./ghostty/gpu/WebGpuTerminalRuntime";
import {
  ghosttySessionDiagnostics,
  ghosttySessionResourceTotals,
} from "./ghostty/sessionDiagnostics";
import { webGlTerminalRuntimeDiagnostics } from "./ghostty/webgl/WebGlTerminalRuntime";
import { BoundedResourceTrace } from "./lib/BoundedResourceTrace";
import { terminalCanvasDiagnostics } from "./lib/canvasDiagnostics";
import { ptyTransportDiagnostics } from "./lib/ptyBridge";

export function terminalDebugStats(renderer: TerminalRenderer) {
  const ghosttyCore = adaptedCoreDiagnostics();
  return {
    schemaVersion: 1,
    timestamp: Date.now(),
    presentation: windowPresentationDiagnostics(),
    wasmVariant: ghosttyCore?.wasmVariant ?? null,
    renderer: {
      ...terminalRendererReport(renderer),
      devicePixelRatio: window.devicePixelRatio,
      canvases: terminalCanvasDiagnostics(),
    },
    ptyTransport: ptyTransportDiagnostics(),
    ghosttyCore,
    ghosttyWebGpu: webGpuTerminalRuntimeDiagnostics(),
    ghosttyWebGl: webGlTerminalRuntimeDiagnostics(),
    ghosttySessions: ghosttySessionDiagnostics(),
    ghosttyResources: ghosttySessionResourceTotals(),
    terminalResizeInteractionActive: terminalResizeInteractionActive(),
    domCanvases: document.querySelectorAll("canvas").length,
    jsHeapBytes:
      (performance as unknown as { memory?: { usedJSHeapSize: number } }).memory
        ?.usedJSHeapSize ?? null,
  };
}

async function terminalDebugSnapshot(renderer: TerminalRenderer) {
  const native = await invoke("pty_diagnostics");
  return { ...terminalDebugStats(renderer), native };
}

export function installTerminalDiagnostics(
  renderer: () => TerminalRenderer,
): void {
  Object.assign(window, {
    __teraxTerm: () => terminalDebugStats(renderer()),
    __teraxTermSnapshot: () => terminalDebugSnapshot(renderer()),
    __teraxTermTrace: recordTerminalResources,
  });
}

let activeTrace: { stop: () => unknown } | null = null;

function recordTerminalResources() {
  activeTrace?.stop();
  const trace = new BoundedResourceTrace<ReturnType<typeof resourceSample>>();
  const capture = () => trace.record(resourceSample());
  const unsubscribe = subscribeWindowPresentation(capture);
  const timer = setInterval(capture, 1_000);
  const deadline = setTimeout(() => recording.stop(), 10 * 60_000);
  let stopped = false;
  const recording = {
    snapshot: () => trace.snapshot(),
    stop: () => {
      if (!stopped) {
        stopped = true;
        clearInterval(timer);
        clearTimeout(deadline);
        capture();
        unsubscribe();
        if (activeTrace === recording) activeTrace = null;
      }
      return trace.snapshot();
    },
  };
  activeTrace = recording;
  return recording;
}

function resourceSample() {
  const gpu = webGpuTerminalRuntimeDiagnostics();
  const gl = webGlTerminalRuntimeDiagnostics();
  return {
    timestamp: Date.now(),
    presentation: windowPresentationDiagnostics(),
    core: adaptedCoreDiagnostics(),
    surfaces: ghosttySessionResourceTotals(),
    webgpu: gpu && {
      canvases: gpu.canvases,
      atlasCount: gpu.atlasCount,
      atlasBytes: gpu.atlasBytes,
      atlasCpuBytes: gpu.atlasCpuBytes,
      stagingBytes: gpu.stagingBytes,
      inFlightFrames: gpu.inFlightFrames,
      submittedFrames: gpu.submittedFrames,
      deviceRecoveries: gpu.deviceRecoveries,
    },
    webgl: gl,
  };
}

if (import.meta.hot) import.meta.hot.dispose(() => activeTrace?.stop());
