import { describe, expect, it, vi } from "vitest";
import {
  createOsc7HostFilter,
  createSessionOsc7HostFilter,
  isLocalOsc7Host,
  parseOsc7,
  parseOsc52Clipboard,
} from "./osc-handlers";
import { GhosttySemanticEventRouter } from "@/modules/terminal/ghostty/core/GhosttySemanticEventRouter";
vi.mock("@/lib/platform", () => ({ IS_WINDOWS: true }));

describe("terminal semantic boundaries", () => {
  it.each([
    ["file:///c/Users/leo/project", "C:/Users/leo/project"],
    ["file:///C:/Users/me/project", "C:/Users/me/project"],
    ["file://host/home/me/a%20b", "/home/me/a b"],
    // cmd.exe prompts: raw backslashes, spaces and characters a URL would escape.
    ["file://BOX/C:\\Users\\me\\proj", "C:/Users/me/proj"],
    ["file:///D:\\My Docs\\100% real #1", "D:/My Docs/100% real #1"],
    // a literal percent in a cmd.exe folder name is not an escape
    ["file://BOX/C:\\Users\\a%20b\\c%2Fd", "C:/Users/a%20b/c%2Fd"],
    ["file://BOX/C:\\", "C:/"],
    ["file://BOX/\\\\server\\share\\dir", "//server/share/dir"],
    // while the encoded form every other shell sends still decodes
    ["file:///C:/Users/a%20b", "C:/Users/a b"],
    ["https://example.com/path", null],
  ])("normalizes cwd %s", (uri, expected) =>
    expect(parseOsc7(uri)?.path ?? null).toBe(expected),
  );

  it("extracts the host", () => {
    expect(parseOsc7("file://Box.local/home/me")).toEqual({
      host: "Box.local",
      path: "/home/me",
    });
    expect(parseOsc7("file:///home/me")?.host).toBe("");
  });

  it.each([
    ["", "mac.local", true],
    ["localhost", "mac.local", true],
    ["Mac.local", "mac", true],
    ["mac", "Mac.local", true],
    ["mac.lan", "mac.lan", true],
    ["mac", "mac.lan", true],
    ["remote", "mac", false],
    ["remote", null, true],
    ["remote", "", true],
  ])("local tab host %s vs %s", (host, own, expected) =>
    expect(isLocalOsc7Host(host, own)).toBe(expected),
  );

  it("pins the first host on an ssh tab", () => {
    const accept = createOsc7HostFilter({
      ssh: true,
      getLocalHostname: () => "mac",
    });
    expect(accept("")).toBe(false);
    expect(accept("Dev-Box")).toBe(true);
    expect(accept("dev-box")).toBe(true);
    expect(accept("other")).toBe(false);
  });

  it("tracks the remote host's cwd in an ssh session", () => {
    const onCwd = vi.fn();
    const router = new GhosttySemanticEventRouter(
      { onCwd },
      createSessionOsc7HostFilter(
        { kind: "ssh", host: "dev-box" },
        () => "mac",
      ),
    );
    router.handle({ type: "pwd", uri: "file://dev-box.example.com/srv/app" });
    router.handle({ type: "pwd", uri: "file://other-box/etc" });
    router.handle({ type: "pwd", uri: "file://dev-box.example.com/home/me" });
    expect(onCwd.mock.calls).toEqual([["/srv/app"], ["/home/me"]]);
  });

  it("keeps the local host check outside ssh sessions", () => {
    for (const env of [undefined, { kind: "local" } as const]) {
      const accept = createSessionOsc7HostFilter(env, () => "mac");
      expect(accept("dev-box")).toBe(false);
      expect(accept("mac.local")).toBe(true);
    }
  });

  it("filters foreign hosts in the router", () => {
    const onCwd = vi.fn();
    const router = new GhosttySemanticEventRouter(
      { onCwd },
      createOsc7HostFilter({ ssh: false, getLocalHostname: () => "mac" }),
    );
    router.handle({ type: "pwd", uri: "file://remote/srv" });
    router.handle({ type: "pwd", uri: "file://mac.local/Users/me" });
    expect(onCwd.mock.calls).toEqual([["/Users/me"]]);
  });

  it("rejects cwd during command input and output, then accepts the local prompt", () => {
    const onCwd = vi.fn();
    const router = new GhosttySemanticEventRouter({ onCwd });
    router.handle({ type: "prompt-start" });
    router.handle({ type: "pwd", uri: "file:///home/me" });
    router.handle({ type: "prompt-end" });
    router.handle({ type: "pwd", uri: "file:///etc" });
    router.handle({ type: "end-of-input" });
    router.handle({ type: "pwd", uri: "file:///private" });
    router.handle({ type: "end-of-command", exitCode: 0 });
    router.handle({ type: "pwd", uri: "file:///home/me/project" });
    expect(onCwd.mock.calls).toEqual([["/home/me"], ["/home/me/project"]]);
  });

  it.each([
    ["c;SGVsbG8=", "Hello"],
    ["c;zrsg5pel5pys6Kqe", "λ 日本語"],
    ["p;SGVsbG8=", null],
    ["c;?", null],
    ["c;bad base64!", null],
    ["c;/w==", null],
  ])("validates clipboard payload %s", (payload, expected) =>
    expect(parseOsc52Clipboard(payload)).toBe(expected),
  );

  it("rejects oversized clipboard writes", () =>
    expect(parseOsc52Clipboard(`c;${"A".repeat(1_398_110)}`)).toBeNull());
});
