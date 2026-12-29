// @vitest-environment jsdom
import { cleanup, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { ProjectGlyph } from "../ProjectGlyph";

const native = vi.hoisted(() => ({
  workspaceProjectIcon: vi.fn(),
  assetRevoke: vi.fn(async (_token: string) => {}),
  assetGrant: vi.fn(),
}));
vi.mock("@/core/commands", () => ({ commands: native }));
vi.mock("../FileIcon", () => ({ FolderIcon: () => <span>folder</span> }));
vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => `asset://localhost/${path}`,
}));
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

async function settle() {
  await Promise.resolve();
  await Promise.resolve();
  flush();
}

it("shares an opened icon until the last view closes", async () => {
  native.workspaceProjectIcon.mockResolvedValueOnce(["/one/logo.svg", "key"]);
  const a = render(() => <ProjectGlyph name="one" root="/one" />);
  const b = render(() => (
    <ProjectGlyph name="one" root="/one" icon="/one/logo.svg" />
  ));
  await settle();
  expect(native.workspaceProjectIcon).toHaveBeenCalledExactlyOnceWith("/one");
  expect(native.assetGrant).not.toHaveBeenCalled();
  expect(a.container.querySelector("img")?.src).toContain("logo.svg?token=key");
  a.unmount();
  await settle();
  expect(native.assetRevoke).not.toHaveBeenCalled();
  b.unmount();
  await settle();
  expect(native.assetRevoke).toHaveBeenCalledExactlyOnceWith("key");
});

it("revokes a late reply even when the same root is mounted again", async () => {
  const [root, setRoot] = createSignal("/one");
  let finish!: (value: [string, string]) => void;
  const pending = new Promise<[string, string]>((resolve) => {
    finish = resolve;
  });
  native.workspaceProjectIcon
    .mockReturnValueOnce(pending)
    .mockResolvedValueOnce(["/one/icon.png", "new"]);
  const view = render(() => <ProjectGlyph name="one" root={root()} />);
  setRoot("");
  flush();
  setRoot("/one");
  await settle();
  finish(["/one/icon.png", "old"]);
  await settle();
  expect(native.assetRevoke).toHaveBeenCalledExactlyOnceWith("old");
  expect(view.container.querySelector("img")?.src).toContain("token=new");
});

it("skips absent, undiscovered and network roots and never grants picker hints", async () => {
  render(() => (
    <>
      <ProjectGlyph name="private" />
      <ProjectGlyph name="remote" root="//wsl.localhost/Linux/home/user" />
      <ProjectGlyph name="missing" root="/missing" icon={null} />
      <ProjectGlyph name="hint" icon="/unsafe/icon.png" />
    </>
  ));
  await settle();
  expect(native.workspaceProjectIcon).not.toHaveBeenCalled();
  expect(native.assetGrant).not.toHaveBeenCalled();
});

it("falls back on failure, a path-only reply from an old host or a missing file", async () => {
  native.workspaceProjectIcon
    .mockRejectedValueOnce(new Error("not available"))
    .mockResolvedValueOnce("/old/icon.png")
    .mockResolvedValueOnce(null);
  const view = render(() => (
    <>
      <ProjectGlyph name="failed" root="/failed" />
      <ProjectGlyph name="old" root="/old" />
      <ProjectGlyph name="none" root="/none" />
    </>
  ));
  await settle();
  expect(view.container.querySelector("img")).toBeNull();
  expect(view.container.textContent).toBe("folderfolderfolder");
  expect(native.assetGrant).not.toHaveBeenCalled();
  view.unmount();
  await settle();
  expect(native.assetRevoke).not.toHaveBeenCalled();
});
