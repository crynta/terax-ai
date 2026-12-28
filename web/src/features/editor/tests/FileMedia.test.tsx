import { commands } from "@/core/commands";
import type { WorkspaceEnv } from "@/core/commands";
import { FileMedia } from "@/features/editor/FileMedia";
import { cleanup, render } from "@solidjs/testing-library";
import { installWindowActivity } from "@/features/theme/windowActivity";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@/core/commands", () => ({
  commands: {
    assetGrant: vi.fn().mockResolvedValue("grant"),
    assetRevoke: vi.fn().mockResolvedValue(null),
  },
}));

vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => `asset://localhost${path}`,
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  vi.restoreAllMocks();
});

it.each([
  ["image", "png", "img", "alt"],
  ["pdf", "pdf", "iframe", "title"],
] as const)(
  "keeps %s visible in an inactive window",
  async (kind, extension, tag, label) => {
    const view = render(() => (
      <FileMedia
        kind={kind}
        path={`/test/sample.${extension}`}
        workspace={null}
        active
      />
    ));
    const stop = installWindowActivity({
      root: document.documentElement,
      doc: document,
      bindFocus: (listener) => {
        listener(false);
        return () => {};
      },
    });
    try {
      await vi.waitFor(() => {
        const element = view.container.querySelector(tag);
        expect(element?.getAttribute("src")).toBe(
          `asset://localhost/test/sample.${extension}?token=grant`,
        );
        expect(element?.getAttribute(label)).toBe(`sample.${extension}`);
        expect(element?.hidden).toBe(false);
      });
    } finally {
      stop();
    }
    view.unmount();
    expect(commands.assetRevoke).toHaveBeenCalledExactlyOnceWith("grant");
  },
);

it.each([
  ["video", "mp4"],
  ["audio", "mp3"],
] as const)(
  "pauses and hides %s while inactive, and pauses again on close",
  async (kind, extension) => {
    const pause = vi
      .spyOn(HTMLMediaElement.prototype, "pause")
      .mockImplementation(() => {});
    const [selected, setSelected] = createSignal(true);
    let focus: ((value: boolean) => void) | undefined;
    const stop = installWindowActivity({
      root: document.documentElement,
      doc: document,
      bindFocus: (listener) => {
        focus = listener;
        return () => {};
      },
    });
    const view = render(() => (
      <FileMedia
        kind={kind}
        path={`/test/sample.${extension}`}
        workspace={null}
        active={selected()}
      />
    ));
    try {
      await vi.waitFor(() =>
        expect(view.container.querySelector(kind)).toBeTruthy(),
      );
      const media = view.container.querySelector(kind);
      if (!media) throw new Error("Missing media element");
      expect(media.controls).toBe(true);
      expect(media.preload).toBe("metadata");
      expect(media.autoplay).toBe(false);
      expect(media.hidden).toBe(false);
      focus?.(false);
      flush();
      expect(media.hidden).toBe(true);
      const beforePlay = pause.mock.calls.length;
      media.dispatchEvent(new Event("play"));
      expect(pause).toHaveBeenCalledTimes(beforePlay + 1);

      focus?.(true);
      flush();
      expect(media.hidden).toBe(false);
      const activeCalls = pause.mock.calls.length;
      media.dispatchEvent(new Event("play"));
      expect(pause).toHaveBeenCalledTimes(activeCalls);

      setSelected(false);
      flush();
      expect(media.hidden).toBe(true);
      const beforeClose = pause.mock.calls.length;
      view.unmount();
      expect(pause).toHaveBeenCalledTimes(beforeClose + 1);
      media.dispatchEvent(new Event("play"));
      expect(pause).toHaveBeenCalledTimes(beforeClose + 1);
      expect(commands.assetRevoke).toHaveBeenCalledExactlyOnceWith("grant");
    } finally {
      stop();
    }
  },
);

it("keeps the grant for an equivalent workspace and renews it for another", async () => {
  const [workspace, setWorkspace] = createSignal<WorkspaceEnv>({
    kind: "wsl",
    distro: "Ubuntu",
  });
  const view = render(() => (
    <FileMedia
      kind="image"
      path="/test/sample.png"
      workspace={workspace()}
      active
    />
  ));
  await vi.waitFor(() =>
    expect(view.container.querySelector("img")).toBeTruthy(),
  );

  setWorkspace({ kind: "wsl", distro: "Ubuntu" });
  flush();
  await Promise.resolve();
  expect(commands.assetGrant).toHaveBeenCalledTimes(1);
  expect(commands.assetRevoke).not.toHaveBeenCalled();

  setWorkspace({ kind: "wsl", distro: "Debian" });
  flush();
  await Promise.resolve();
  expect(commands.assetGrant).toHaveBeenCalledTimes(2);
  expect(commands.assetRevoke).toHaveBeenCalledExactlyOnceWith("grant");
});

it("retries a failed grant before displaying the asset", async () => {
  vi.mocked(commands.assetGrant).mockRejectedValueOnce("access denied");
  const view = render(() => (
    <FileMedia kind="image" path="/test/sample.png" workspace={null} active />
  ));

  expect((await view.findByRole("alert")).textContent).toContain(
    "access denied",
  );
  expect(view.queryByRole("img")).toBeNull();

  view.getByRole("button", { name: "Retry" }).click();
  expect(await view.findByRole("img")).toBeTruthy();
  expect(commands.assetGrant).toHaveBeenCalledTimes(2);
});
