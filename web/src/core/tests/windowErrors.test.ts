import { expect, it, vi } from "vitest";
import { installWindowErrorLogging } from "../windowErrors";
const { error } = vi.hoisted(() => ({ error: vi.fn(async () => {}) }));
vi.mock("@tauri-apps/plugin-log", () => ({ error }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true }));

it("sends uncaught exceptions and rejected promises to the native release log", () => {
  vi.stubEnv("PROD", true);
  const dispose = installWindowErrorLogging();
  try {
    window.dispatchEvent(new ErrorEvent("error", { message: "render failed" }));
    window.dispatchEvent(
      Object.assign(new Event("unhandledrejection"), {
        reason: "write failed",
      }),
    );
    expect(error.mock.calls).toEqual([
      ["[webview] error: render failed"],
      ["[webview] unhandled rejection: write failed"],
    ]);
  } finally {
    dispose?.();
    vi.unstubAllEnvs();
  }
});

it("leaves error reporting to the developer console outside release builds", () => {
  vi.stubEnv("PROD", false);
  try {
    error.mockClear();
    expect(installWindowErrorLogging()).toBeUndefined();
    window.dispatchEvent(new ErrorEvent("error", { message: "local failure" }));
    expect(error).not.toHaveBeenCalled();
  } finally {
    vi.unstubAllEnvs();
  }
});
