import { createRoot, createSignal, flush } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createTerminalSession } from "../createTerminalSession";

const attachment = vi.hoisted(() => ({
  setFont: vi.fn(),
  setPresentation: vi.fn(),
  setCursorOptions: vi.fn(),
  dispose: vi.fn(),
}));
const session = vi.hoisted(() => ({
  mount: vi.fn(() => attachment),
  applyTheme: vi.fn(),
}));
vi.mock("@/features/terminal/ghostty/ghosttySession", () => ({
  mountGhosttySession: session.mount,
  ghosttyBackendForLeaf: () => undefined,
  ghosttySessionActions: () => ({ applyTheme: session.applyTheme }),
}));

const services = {};
const font = {
  family: "monospace",
  size: 14,
  lineHeight: 1.2,
  letterSpacing: 0,
  weight: "400",
};
const defaults = {
  terminalRenderer: "webgl",
  terminalCursorBlink: false,
  terminalCursorStyle: "bar",
};
const [getFont, setFont] = createSignal(font);
const [getSettings, setSettings] = createSignal(defaults);
const [themeRevision, setThemeRevision] = createSignal(0);
vi.mock("../sessionServices", () => ({
  useTerminalSessionServices: () => ({
    services,
    settings: getSettings,
    font: getFont,
    themeRevision,
  }),
}));

afterEach(() => {
  setFont(font);
  setSettings(defaults);
  setThemeRevision(0);
  flush();
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});

describe("Solid terminal session adapter", () => {
  it.each(["container", "focus"])(
    "passes focus to the replacement when %s changes first",
    (first) => {
      vi.stubGlobal(
        "requestAnimationFrame",
        vi.fn(() => 1),
      );
      vi.stubGlobal("cancelAnimationFrame", vi.fn());
      const previous = {
        ...attachment,
        setPresentation: vi.fn(),
        dispose: vi.fn(),
      };
      session.mount.mockReturnValueOnce(previous);
      const [container, setContainer] = createSignal(
        document.createElement("div"),
      );
      const [focused, setFocused] = createSignal(false);
      const dispose = createRoot((dispose) => {
        createTerminalSession({
          container,
          leafId: 7,
          tabId: 4,
          focused,
          visible: () => true,
          blocks: false,
        });
        return dispose;
      });
      try {
        flush();
        expect(previous.setPresentation).toHaveBeenCalledWith(true, false);
        previous.setPresentation.mockClear();
        if (first === "focus") setFocused(true);
        setContainer(document.createElement("div"));
        if (first === "container") setFocused(true);
        flush();
        expect(previous.dispose).toHaveBeenCalledOnce();
        expect(previous.setPresentation).not.toHaveBeenCalled();
        expect(attachment.setPresentation).toHaveBeenCalledExactlyOnceWith(
          true,
          true,
        );
      } finally {
        dispose();
      }
    },
  );

  it("replays presentation and cursor preferences when the container reattaches", () => {
    vi.stubGlobal(
      "requestAnimationFrame",
      vi.fn(() => 1),
    );
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const [container, setContainer] = createSignal<HTMLDivElement>();
    const [focused, setFocused] = createSignal(false);
    const [visible, setVisible] = createSignal(false);
    const dispose = createRoot((dispose) => {
      createTerminalSession({
        container,
        leafId: 7,
        tabId: 4,
        focused,
        visible,
        blocks: false,
      });
      return dispose;
    });
    try {
      setContainer(document.createElement("div"));
      flush();
      setContainer(undefined);
      flush();
      expect(attachment.dispose).toHaveBeenCalledOnce();
      vi.clearAllMocks();
      setVisible(true);
      setFocused(true);
      setFont({ ...font, size: 18 });
      setSettings({
        ...defaults,
        terminalCursorBlink: true,
        terminalCursorStyle: "block",
      });
      flush();
      expect(attachment.setPresentation).not.toHaveBeenCalled();
      expect(attachment.setCursorOptions).not.toHaveBeenCalled();
      const host = document.createElement("div");
      setContainer(host);
      flush();
      expect(session.mount).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({
          container: host,
          font: { ...font, size: 18 },
        }),
      );
      expect(attachment.setPresentation).toHaveBeenCalledExactlyOnceWith(
        true,
        true,
      );
      expect(attachment.setCursorOptions).toHaveBeenCalledExactlyOnceWith(
        true,
        "block",
      );
    } finally {
      dispose();
    }
  });

  it("updates a single session as focus, visibility and settings change", () => {
    const frame = vi.fn((apply: FrameRequestCallback) => {
      apply(0);
      return 1;
    });
    vi.stubGlobal("requestAnimationFrame", frame);
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const [container, setContainer] = createSignal<HTMLDivElement>();
    const [visible, setVisible] = createSignal(true);
    const [focused, setFocused] = createSignal(true);
    const host = document.createElement("div");

    const dispose = createRoot((dispose) => {
      const terminal = createTerminalSession({
        container,
        leafId: 12,
        tabId: 9,
        initialCwd: "/workspace",
        visible,
        focused,
        blocks: true,
      });
      expect(terminal.backend).toBe("ghostty-webgl");
      return dispose;
    });
    try {
      flush();
      expect(session.mount).not.toHaveBeenCalled();

      setContainer(host);
      flush();
      expect(session.mount).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({
          leafId: 12,
          tabId: 9,
          container: host,
          initialCwd: "/workspace",
          blocks: true,
          font,
        }),
      );
      expect(attachment.setPresentation).toHaveBeenLastCalledWith(true, true);

      setVisible(false);
      setFocused(false);
      flush();
      expect(attachment.setPresentation).toHaveBeenLastCalledWith(false, false);
      expect(attachment.dispose).not.toHaveBeenCalled();

      setVisible(true);
      setFocused(true);
      setFont({ ...font, size: 19 });
      setSettings({
        terminalRenderer: "webgpu",
        terminalCursorStyle: "block",
        terminalCursorBlink: true,
      });
      const appliedBefore = session.applyTheme.mock.calls.length;
      setThemeRevision(1);
      flush();
      expect(attachment.setPresentation).toHaveBeenLastCalledWith(true, true);
      expect(attachment.setFont).toHaveBeenLastCalledWith({
        ...font,
        size: 19,
      });
      expect(attachment.setCursorOptions).toHaveBeenLastCalledWith(
        true,
        "block",
      );
      expect(session.applyTheme).toHaveBeenCalledTimes(appliedBefore + 1);
      expect(session.mount).toHaveBeenCalledTimes(1);
    } finally {
      dispose();
    }
    expect(attachment.dispose).toHaveBeenCalledTimes(1);
  });
});
