import { beforeEach, describe, expect, it, vi } from "vitest";
import { installWindowErrorLogging } from "../windowErrors";

const { error } = vi.hoisted(() => ({ error: vi.fn(async () => {}) }));
vi.mock("@tauri-apps/plugin-log", () => ({ error }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true }));

beforeEach(() => {
  error.mockClear();
});

describe("release logs", () => {
  beforeEach(() => {
    vi.stubEnv("PROD", true);
    const dispose = installWindowErrorLogging();
    return () => {
      dispose?.();
      vi.unstubAllEnvs();
    };
  });

  it("sends uncaught exceptions and rejected promises to the native release log", async () => {
    window.dispatchEvent(new ErrorEvent("error", { message: "render failed" }));
    window.dispatchEvent(
      Object.assign(new Event("unhandledrejection"), {
        reason: "write failed",
      }),
    );
    await vi.dynamicImportSettled();
    expect(error.mock.calls).toEqual([
      ["[webview] error: render failed"],
      ["[webview] unhandled rejection: write failed"],
    ]);
  });

  it("omits URL credentials, queries and fragments from the release log", async () => {
    const failure = new Error("request failed");
    failure.stack =
      "Error: https://user:pass@example.test/search?q=private&page=2#result failed\n" +
      "    at load (http://tauri.localhost/assets/app.js:3:8)\n" +
      "    at render (http://tauri.localhost/assets/app.js?v=private:9:12)\n" +
      "    at eval (eval at load (http://tauri.localhost/app.js?v=1:2:3), <anonymous>:4:5)\n" +
      "render@https://example.test/script.js#private:5:6";
    window.dispatchEvent(new ErrorEvent("error", { error: failure }));
    window.dispatchEvent(
      Object.assign(new Event("unhandledrejection"), {
        reason:
          "Retry? HTTP://example.test/#draft or https://example.test/@me?q=notes:1:2",
      }),
    );
    await vi.dynamicImportSettled();
    expect(error.mock.calls).toEqual([
      [
        "[webview] error: Error: https://[redacted]@example.test/search?[redacted] failed\n" +
          "    at load (http://tauri.localhost/assets/app.js:3:8)\n" +
          "    at render (http://tauri.localhost/assets/app.js?[redacted])\n" +
          "    at eval (eval at load (http://tauri.localhost/app.js?[redacted]), <anonymous>:4:5)\n" +
          "render@https://example.test/script.js#[redacted]",
      ],
      [
        "[webview] unhandled rejection: Retry? HTTP://example.test/#[redacted] or https://example.test/@me?[redacted]",
      ],
    ]);
  });

  it("keeps punctuation but never interprets rejection text as a frame", async () => {
    const reason = [
      'Request failed (https://user:pa"ss@example.test/a?payload={"note":"draft"})',
      "Request failed@https://example.test/?q=:123:456",
      "    at https://example.test/?q=notes:1:2",
    ].join("\n");
    window.dispatchEvent(
      Object.assign(new Event("unhandledrejection"), { reason }),
    );
    await vi.dynamicImportSettled();
    expect(error).toHaveBeenCalledWith(
      "[webview] unhandled rejection: Request failed (https://[redacted]@example.test/a?[redacted])\n" +
        "Request failed@https://example.test/?[redacted]\n" +
        "    at https://example.test/?[redacted]",
    );
  });

  it.each(["Error", "API:Error", "API: Error"])(
    "separates multiline %s messages from WebKit frames",
    async (name) => {
      const failure = new Error(
        "offline\n    at https://example.test/?q=:123:456",
      );
      failure.name = name;
      failure.stack = [
        failure.toString(),
        "global code@https://example.test/app.js?v=1:10:5",
      ].join("\n");
      window.dispatchEvent(
        new ErrorEvent("error", {
          error: failure,
          filename: "https://example.test/?q=",
          lineno: 123,
          colno: 456,
        }),
      );
      window.dispatchEvent(
        Object.assign(new Event("unhandledrejection"), { reason: failure }),
      );
      await vi.dynamicImportSettled();
      const expected =
        name +
        ": offline\n    at https://example.test/?[redacted]\n" +
        "global code@https://example.test/app.js?[redacted]";
      expect(error.mock.calls).toEqual([
        [`[webview] error: ${expected}`],
        [`[webview] unhandled rejection: ${expected}`],
      ]);
    },
  );

  it.each(["", ",", ";", "|"])(
    "redacts both URLs separated by %j",
    async (separator) => {
      const message = `https://a.test/x${separator}https://user:pass@b.test/y?q=1`;
      window.dispatchEvent(new ErrorEvent("error", { message }));
      await vi.dynamicImportSettled();
      expect(error).toHaveBeenCalledWith(
        `[webview] error: https://a.test/x${separator}https://[redacted]@b.test/y?[redacted]`,
      );
    },
  );

  it.each([
    ["https://a.test/?q=1,https://b.test/y", "https://a.test/?[redacted]"],
    [
      "https://a.test/#draft;https://b.test/private",
      "https://a.test/#[redacted]",
    ],
    [
      "https://a.test/?q=1, https://b.test/y",
      "https://a.test/?[redacted] https://b.test/y",
    ],
    ['"https://a.test/?q=2",status=500', '"https://a.test/?[redacted]'],
    [
      "https://a.test/?redirect=https://b.test/callback&token=private",
      "https://a.test/?[redacted]",
    ],
    ['"https://a.test/p?q="secret",status=500', '"https://a.test/p?[redacted]'],
    [
      '"https://a.test/?q="part",token=private"',
      '"https://a.test/?[redacted]"',
    ],
  ])("redacts query text in %s", async (message, expected) => {
    window.dispatchEvent(new ErrorEvent("error", { message }));
    await vi.dynamicImportSettled();
    expect(error).toHaveBeenCalledWith(`[webview] error: ${expected}`);
  });

  it("keeps a frame position only when the webview confirms the full URL and coordinates", async () => {
    const failure = new Error("offline");
    failure.stack = [
      "    at load (https://a.test/app.js?v=1:10:5)",
      "    at eval (eval at load (https://a.test/app.js?v=1:10:5), <anonymous>:4:5)",
      "global code@https://a.test/app.js?v=1:10:5",
      "    at render (https://a.test/app.js?v=1:12:8)",
      "    at start (https://a.test/app.js?v=2:10:5)",
    ].join("\n");
    window.dispatchEvent(
      new ErrorEvent("error", {
        error: failure,
        filename: "https://a.test/app.js?v=1",
        lineno: 10,
        colno: 5,
      }),
    );
    await vi.dynamicImportSettled();
    expect(error).toHaveBeenCalledWith(
      "[webview] error:     at load (https://a.test/app.js?[redacted]:10:5)\n" +
        "    at eval (eval at load (https://a.test/app.js?[redacted]:10:5), <anonymous>:4:5)\n" +
        "global code@https://a.test/app.js?[redacted]:10:5\n" +
        "    at render (https://a.test/app.js?[redacted])\n" +
        "    at start (https://a.test/app.js?[redacted])",
    );
  });

  it("keeps a WebKit frame when its path contains the error message", async () => {
    const failure = new Error("app");
    failure.stack = "load@https://example.test/app.js?v=1:10:5";
    window.dispatchEvent(
      new ErrorEvent("error", {
        error: failure,
        filename: "https://example.test/app.js?v=1",
        lineno: 10,
        colno: 5,
      }),
    );
    await vi.dynamicImportSettled();
    expect(error).toHaveBeenCalledWith(
      "[webview] error: load@https://example.test/app.js?[redacted]:10:5",
    );
  });
});

it("leaves error reporting to the developer console outside release builds", async () => {
  vi.stubEnv("PROD", false);
  try {
    expect(installWindowErrorLogging()).toBeUndefined();
    window.dispatchEvent(new ErrorEvent("error", { message: "local failure" }));
    await vi.dynamicImportSettled();
    expect(error).not.toHaveBeenCalled();
  } finally {
    vi.unstubAllEnvs();
  }
});
