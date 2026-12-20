import { repositorySummary } from "@/app/repositorySummary";
import type { ContextInput_Deserialize, WorkspaceEnv } from "@/core/commands";
import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({
  scmPlanContext: vi.fn(),
  scmGetTarget: vi.fn(async () => null),
  scmOpen: vi.fn(),
  scmSetTarget: vi.fn(),
  gitWatch: vi.fn(async (root: string) => ({
    watching: true,
    repo: root,
    watchedDirs: 1,
    truncated: false,
    reason: null,
  })),
  gitUnwatch: vi.fn(async () => null),
}));
vi.mock("@/core/commands", () => ({ commands: native }));
vi.mock("@/core/state", () => ({
  useStateStreamToken: () => () => "session",
  useTopic: () => ({}),
}));

afterEach(cleanup);

it("drops a late repository resolution and scopes pinning to the new workspace", async () => {
  let finish!: (value: unknown) => void;
  const [scope, setScope] = createSignal("old");
  const [hidden, hide] = createSignal(false);
  const local = { kind: "local" } as const;
  const wsl = { kind: "wsl", distro: "Ubuntu" } as const;
  const environment = (): WorkspaceEnv => (scope() === "old" ? local : wsl);
  let repo!: ReturnType<typeof repositorySummary>;
  const result = (path: string) => ({
    repoRoot: path,
    repoId: path,
    summaryTopic: `git:${path}`,
    filesTopic: `git:${path}:files`,
  });
  native.scmPlanContext.mockImplementation(
    async (_id: string, _env: string, input: ContextInput_Deserialize) => ({
      summaryPath: input.explorerRoot,
      graphPath: input.explorerRoot,
      live: !input.sidebarCollapsed,
    }),
  );
  native.scmOpen.mockImplementation(async (path) =>
    path === "/old"
      ? new Promise((resolve) => {
          finish = resolve;
        })
      : result(path),
  );
  render(() => {
    repo = repositorySummary({
      native: true,
      spaceId: scope,
      env: environment,
      root: () => `/${scope()}`,
      cwd: () => null,
      tab: () => undefined,
      hasGitTab: () => false,
      sidebar: () => "source-control",
      collapsed: hidden,
      decorations: () => true,
      showBranch: () => false,
    });
    return <div>{repo.topics()?.repoId}</div>;
  });
  await waitFor(() =>
    expect(native.scmOpen).toHaveBeenCalledWith("/old", local, "session"),
  );
  setScope("new");
  flush();
  await waitFor(() => expect(repo.topics()?.repoId).toBe("/new"));
  finish(result("/old"));
  await Promise.resolve();
  flush();
  expect(repo.topics()?.repoId).toBe("/new");
  await waitFor(() =>
    expect(native.gitWatch).toHaveBeenCalledWith("/new", wsl),
  );
  await repo.setTarget("/new");
  expect(native.scmSetTarget).toHaveBeenCalledExactlyOnceWith(
    "new",
    "wsl:Ubuntu",
    "/new",
    "session",
  );
  hide(true);
  flush();
  await waitFor(() => expect(repo.topics()).toBeUndefined());
  await waitFor(() => expect(native.gitUnwatch).toHaveBeenCalledWith("/new"));

  let finishWatch!: () => void;
  native.gitWatch.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finishWatch = () =>
          resolve({
            watching: true,
            repo: "late-watch-key",
            watchedDirs: 1,
            truncated: false,
            reason: null,
          });
      }),
  );
  hide(false);
  flush();
  await waitFor(() => expect(finishWatch).toBeTypeOf("function"));
  hide(true);
  flush();
  await waitFor(() => expect(repo.graphPath()).toBe("/new"));
  expect(repo.topics()).toBeUndefined();
  finishWatch();
  await waitFor(() =>
    expect(native.gitUnwatch).toHaveBeenCalledWith("late-watch-key"),
  );
});
