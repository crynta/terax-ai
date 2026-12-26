import { afterEach, describe, expect, it, vi } from "vitest";
import {
  detectPlatform,
  resolveTerminalBackend,
  selectedTerminalBackend,
  selectedTerminalCore,
  setSelectedTerminalBackend,
  terminalBackendFor,
  terminalRendererReport,
} from "../../backend/selection";

const STORAGE_KEY = "terax.experimental.terminal-backend";

describe("terminal backend selection", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("uses Ghostty WebGPU by default", () => {
    expect(selectedTerminalBackend()).toBe("ghostty-webgpu");
  });

  it("uses native VT with absent, legacy, or unknown experiment values", () => {
    const storage = createStorage();
    vi.stubGlobal("window", { localStorage: storage });
    expect(selectedTerminalCore()).toBe("native");
    for (const value of ["ghostty-webgl", "native", "xterm-webgl"]) {
      storage.setItem(STORAGE_KEY, value);
      expect(selectedTerminalCore()).toBe("native");
    }
  });

  it("selects adapted VT only for its explicit override", () => {
    const storage = createStorage();
    vi.stubGlobal("window", { localStorage: storage });
    storage.setItem(STORAGE_KEY, "adapted");
    expect(selectedTerminalCore()).toBe("adapted");
    expect(selectedTerminalBackend()).toBe("ghostty-webgpu");
  });

  it("defaults to native VT when local storage is unavailable", () => {
    vi.stubGlobal("window", {
      get localStorage() {
        throw new Error("storage blocked");
      },
    });
    expect(selectedTerminalCore()).toBe("native");
  });

  it("ignores a retired backend preference", () => {
    const storage = createStorage();
    vi.stubGlobal("window", { localStorage: storage });
    storage.setItem(STORAGE_KEY, "xterm-webgl");

    expect(selectedTerminalBackend()).toBe("ghostty-webgpu");
    expect(storage.getItem(STORAGE_KEY)).toBe("xterm-webgl");
  });

  it("removes the override when restoring the default", () => {
    const storage = createStorage();
    vi.stubGlobal("window", { localStorage: storage });
    setSelectedTerminalBackend("ghostty-webgl");
    setSelectedTerminalBackend("ghostty-webgpu");

    expect(storage.getItem(STORAGE_KEY)).toBeNull();
    expect(selectedTerminalBackend()).toBe("ghostty-webgpu");
  });

  it("detects the platform from the user agent", () => {
    expect(detectPlatform("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")).toBe(
      "windows",
    );
    expect(detectPlatform("Mozilla/5.0 (X11; Linux x86_64) WebKitGTK")).toBe(
      "linux",
    );
    expect(
      detectPlatform("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)"),
    ).toBe("mac");
    expect(detectPlatform("")).toBe("other");
  });

  describe("renderer setting", () => {
    const gpu = {
      userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
      gpu: {},
    };
    const noGpu = { userAgent: gpu.userAgent };

    it("is WebGPU under Automatic and WebGPU on every platform, with WebGL only by choice", () => {
      for (const userAgent of [
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
        "Mozilla/5.0 (X11; Linux x86_64)",
      ]) {
        vi.stubGlobal("navigator", { userAgent, gpu: {} });
        vi.stubGlobal("window", { localStorage: createStorage() });
        expect(terminalBackendFor("auto"), userAgent).toBe("ghostty-webgpu");
        expect(terminalBackendFor("webgpu"), userAgent).toBe("ghostty-webgpu");
        expect(terminalBackendFor("webgl"), userAgent).toBe("ghostty-webgl");
      }
    });

    it("falls back to WebGL where the webview has no WebGPU, whatever was chosen", () => {
      vi.stubGlobal("navigator", noGpu);
      vi.stubGlobal("window", { localStorage: createStorage() });
      for (const setting of ["auto", "webgpu", "webgl"] as const) {
        expect(terminalBackendFor(setting), setting).toBe("ghostty-webgl");
      }
    });

    it("lets the experimental override steer Automatic but not an explicit choice", () => {
      const storage = createStorage();
      storage.setItem(STORAGE_KEY, "ghostty-webgl");
      vi.stubGlobal("navigator", gpu);
      vi.stubGlobal("window", { localStorage: storage });
      expect(terminalBackendFor("auto")).toBe("ghostty-webgl");
      expect(terminalBackendFor("webgpu")).toBe("ghostty-webgpu");
    });

    it("reports which renderer new terminals use and why", () => {
      vi.stubGlobal("navigator", gpu);
      vi.stubGlobal("window", { localStorage: createStorage() });
      expect(terminalRendererReport()).toEqual({
        platform: "windows",
        setting: "auto",
        preferred: "ghostty-webgpu",
        resolved: "ghostty-webgpu",
        webGpuAvailable: true,
        reason: "automatic",
      });
      expect(terminalRendererReport("webgl")).toMatchObject({
        setting: "webgl",
        resolved: "ghostty-webgl",
        reason: "settings",
      });
      vi.stubGlobal("navigator", noGpu);
      expect(terminalRendererReport("webgpu")).toMatchObject({
        preferred: "ghostty-webgpu",
        resolved: "ghostty-webgl",
        webGpuAvailable: false,
        reason: "WebGPU unavailable",
      });
    });
  });

  it("falls back to Ghostty WebGL and lets renderer errors remain visible", () => {
    expect(
      resolveTerminalBackend("ghostty-webgpu", {
        webGpu: false,
        webGl2: true,
        wasmSimd: true,
      }),
    ).toBe("ghostty-webgl");
    expect(
      resolveTerminalBackend("ghostty-webgpu", {
        webGpu: false,
        webGl2: false,
        wasmSimd: true,
      }),
    ).toBe("ghostty-webgl");
  });

  it("keeps Ghostty available through its scalar core when SIMD is unavailable", () => {
    expect(
      resolveTerminalBackend("ghostty-webgpu", {
        webGpu: true,
        webGl2: true,
        wasmSimd: false,
      }),
    ).toBe("ghostty-webgpu");
    expect(
      resolveTerminalBackend("ghostty-webgpu", {
        webGpu: false,
        webGl2: true,
        wasmSimd: false,
      }),
    ).toBe("ghostty-webgl");
  });
});

function createStorage(): Pick<Storage, "getItem" | "setItem" | "removeItem"> {
  const values = new Map<string, string>();
  return {
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => values.set(key, value),
    removeItem: (key) => values.delete(key),
  };
}
