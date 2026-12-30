import { createRoot, createSignal, flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createAssetGrant } from "../../../core/assetGrant";

const native = vi.hoisted(() => ({
  grant: vi.fn(),
  revoke: vi.fn(),
}));
vi.mock("@/core/commands", () => ({
  commands: { assetGrant: native.grant, assetRevoke: native.revoke },
}));
vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) =>
    `asset://localhost/${encodeURIComponent(path)}`,
}));

const workspace = { kind: "local" } as const;
const file = "/workspace/a.png";
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((complete) => {
    resolve = complete;
  });
  return { promise, resolve };
}

const tick = async () => {
  await Promise.resolve();
  flush();
};

function mount(initial: string | null = file) {
  const [path, setPath] = createSignal(initial);
  const mounted = createRoot((dispose) => ({
    grants: createAssetGrant(path, () => workspace),
    dispose,
  }));
  flush();
  return { ...mounted, setPath };
}

beforeEach(() => {
  vi.resetAllMocks();
  native.revoke.mockResolvedValue(undefined);
});

describe("preview asset grants", () => {
  it("uses the granted boundary for asset URLs and revokes it on close", async () => {
    native.grant.mockResolvedValue("current");
    const { grants, dispose } = mount("/workspace");
    await tick();

    expect(native.grant).toHaveBeenCalledExactlyOnceWith(
      "/workspace",
      workspace,
      null,
    );
    expect(grants.urlFor(file)).toBe(
      "asset://localhost/%2Fworkspace%2Fa.png?token=current",
    );
    dispose();
    expect(native.revoke).toHaveBeenCalledExactlyOnceWith("current");
  });

  it("keeps the grant when the path accessor reads unrelated state", async () => {
    native.grant.mockResolvedValue("stable");
    const [revision, setRevision] = createSignal(0);
    const { grants, dispose } = createRoot((dispose) => ({
      grants: createAssetGrant(
        () => {
          revision();
          return file;
        },
        () => workspace,
      ),
      dispose,
    }));
    flush();
    await tick();
    expect(native.grant).toHaveBeenCalledExactlyOnceWith(file, workspace, null);

    setRevision(1);
    flush();
    expect(native.grant).toHaveBeenCalledOnce();
    expect(native.revoke).not.toHaveBeenCalled();
    expect(grants.urlFor(file)).toContain("?token=stable");

    dispose();
    expect(native.revoke).toHaveBeenCalledExactlyOnceWith("stable");
  });

  it("revokes late grants for a replaced path and a closed preview", async () => {
    const first = deferred<string>();
    const second = deferred<string>();
    native.grant
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise);
    const { grants, dispose, setPath } = mount();
    setPath("/workspace/b.png");
    flush();

    first.resolve("replaced");
    await tick();
    expect(grants.urlFor(file)).toBeNull();
    expect(native.revoke).toHaveBeenCalledExactlyOnceWith("replaced");

    dispose();
    second.resolve("closed");
    await tick();
    expect(native.revoke.mock.calls).toEqual([["replaced"], ["closed"]]);
  });

  it("opens no grant for a missing path and retries a failed grant", async () => {
    native.grant
      .mockRejectedValueOnce("unavailable")
      .mockResolvedValueOnce("retried token");
    const { grants, dispose, setPath } = mount(null);
    expect(native.grant).not.toHaveBeenCalled();
    setPath(file);
    flush();
    await tick();
    expect(grants.error()).toBe("unavailable");
    expect(grants.urlFor(file)).toBeNull();

    grants.retry();
    flush();
    expect(grants.error()).toBeNull();
    await tick();
    expect(grants.urlFor(file)).toContain("?token=retried%20token");
    dispose();
  });
});
