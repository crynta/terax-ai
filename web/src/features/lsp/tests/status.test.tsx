import { commands as editorCommands } from "@/core/editorBindings";
import {
  commands,
  type Settings_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { listen } from "@tauri-apps/api/event";
import { LSP_SERVER_FOUND } from "@/core/lspPresets";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import { toast } from "@/ui/toast";
import defaults from "../../../../../src-tauri/crates/terax-state/src/settings/tests/fixtures/defaults.json";
import { createEditorLsp, LspProvider, useLspRuntime } from "../editorLsp";
import { createLspSessionController } from "../sessionController";
import { LspStatusPill } from "../LspStatusPill";

vi.mock("../sessionController", { spy: true });
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => vi.fn()),
}));
vi.mock("@/core/editorBindings", () => ({ commands: { lspProbe: vi.fn() } }));
vi.mock("@/core/commands", () => ({
  commands: {
    settingsSetLspActivation: vi.fn().mockResolvedValue(null),
    lspResolveRoot: vi.fn(),
  },
}));

beforeAll(() => import("@/ui/AnchoredPopover"));

afterEach(() => {
  cleanup();
  vi.mocked(editorCommands.lspProbe).mockReset();
  vi.clearAllMocks();
  vi.restoreAllMocks();
});

it("offers to enable a detected server through typed settings IPC", async () => {
  vi.mocked(editorCommands.lspProbe).mockResolvedValue(
    "/bin/typescript-language-server",
  );
  const ui = render(() => (
    <LspProvider native environment={{ kind: "local" }}>
      <LspStatusPill filePath="/project/main.ts" />
    </LspProvider>
  ));
  fireEvent.click(
    await ui.findByRole("button", { name: "Enable TypeScript LSP" }),
  );
  expect(editorCommands.lspProbe).toHaveBeenCalledExactlyOnceWith(
    "typescript-language-server",
    false,
  );
  expect(commands.settingsSetLspActivation).toHaveBeenCalledExactlyOnceWith(
    "typescript",
    "enabled",
  );
});

it("rechecks a missing server from the install menu", async () => {
  vi.mocked(editorCommands.lspProbe)
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce("/bin/typescript-language-server");
  const ui = render(() => (
    <LspProvider native environment={{ kind: "local" }}>
      <LspStatusPill filePath="/project/main.ts" />
    </LspProvider>
  ));
  fireEvent.click(
    await ui.findByRole("button", { name: "Install TypeScript LSP" }),
  );
  flush();
  fireEvent.click(await screen.findByRole("button", { name: "Check again" }));
  expect(
    await ui.findByRole("button", { name: "Enable TypeScript LSP" }),
  ).toBeDefined();
  expect(editorCommands.lspProbe).toHaveBeenCalledTimes(2);
});

it("keeps the local language server controls out of WSL workspaces", () => {
  const ui = render(() => (
    <LspProvider native environment={{ kind: "wsl", distro: "Ubuntu" }}>
      <LspStatusPill filePath="/project/main.ts" />
    </LspProvider>
  ));
  flush();
  expect(ui.queryByRole("button")).toBeNull();
  expect(editorCommands.lspProbe).not.toHaveBeenCalled();
});

it("reports a rejected recheck and lets the user retry", async () => {
  const probe = vi
    .mocked(editorCommands.lspProbe)
    .mockResolvedValueOnce(null)
    .mockRejectedValueOnce(new Error("Server check failed"))
    .mockResolvedValueOnce("/bin/typescript-language-server");
  const report = vi.spyOn(toast, "error").mockImplementation(() => "");
  try {
    const ui = render(() => (
      <LspProvider native environment={{ kind: "local" }}>
        <LspStatusPill filePath="/project/main.ts" />
      </LspProvider>
    ));
    const install = await ui.findByRole("button", {
      name: "Install TypeScript LSP",
    });
    fireEvent.click(install);
    fireEvent.click(await screen.findByRole("button", { name: "Check again" }));
    await vi.waitFor(() =>
      expect(report).toHaveBeenCalledWith(
        "Could not check language server",
        expect.objectContaining({ description: "Error: Server check failed" }),
      ),
    );
    const retry = await screen.findByRole<HTMLButtonElement>("button", {
      name: "Check again",
    });
    expect(retry.disabled).toBe(false);
    fireEvent.click(retry);
    expect(
      await ui.findByRole("button", { name: "Enable TypeScript LSP" }),
    ).toBeTruthy();
    expect(probe).toHaveBeenCalledTimes(3);
    expect(probe).toHaveBeenLastCalledWith("typescript-language-server", true);
  } finally {
    report.mockRestore();
  }
});

function mountEditors(enabled = false) {
  const [environment, setEnvironment] = createSignal<WorkspaceEnv>({
    kind: "local",
  });
  const [settings, setSettings] = createSignal({
    ...defaults,
    schemaVersion: 1,
    lspActivation: enabled ? { typescript: "enabled" } : {},
  } as Settings_Serialize);
  function Editor() {
    for (const tabId of [1, 2, 3]) {
      createEditorLsp(() => ({
        tabId,
        path: `/project/file${tabId}.ts`,
        langId: "ts",
        environment:
          tabId === 3 ? { kind: "wsl", distro: "fixture" } : { kind: "local" },
        settings: settings(),
        ready: true,
      }));
    }
    return <LspStatusPill filePath="/project/file1.ts" />;
  }
  const ui = render(() => (
    <LspProvider native settings={settings()} environment={environment()}>
      <Editor />
    </LspProvider>
  ));
  flush();
  return { ui, setSettings, setEnvironment };
}

it("sees an installation while the Settings listener is registering", async () => {
  let register!: (stop: () => void) => void;
  vi.mocked(listen).mockReturnValueOnce(
    new Promise((resolve) => {
      register = resolve;
    }),
  );
  let installed: string | null = null;
  const probe = vi
    .mocked(editorCommands.lspProbe)
    .mockImplementation(async () => installed);
  const resolveRoot = vi
    .mocked(commands.lspResolveRoot)
    .mockResolvedValue(null);
  mountEditors(true);
  await vi.waitFor(() => expect(listen).toHaveBeenCalledOnce());

  installed = "/bin/typescript-language-server";
  register(vi.fn());
  await vi.waitFor(() => expect(resolveRoot).toHaveBeenCalledTimes(2));
  expect(probe).toHaveBeenCalledExactlyOnceWith(
    "typescript-language-server",
    false,
  );
});

it("still probes enabled editors if listener registration fails", async () => {
  const failure = new Error("Listener unavailable");
  const report = vi.spyOn(console, "error").mockImplementation(() => {});
  vi.mocked(listen).mockRejectedValueOnce(failure);
  vi.mocked(editorCommands.lspProbe).mockResolvedValue(
    "/bin/typescript-language-server",
  );
  const resolveRoot = vi
    .mocked(commands.lspResolveRoot)
    .mockResolvedValue(null);
  mountEditors(true);
  await vi.waitFor(() => expect(resolveRoot).toHaveBeenCalledTimes(2));
  expect(report).toHaveBeenCalledWith(failure);
});

it.each(["cached", "pending", "already enabled"])(
  "discovers a newly installed server from Settings (%s)",
  async (initial) => {
    const command = "typescript-language-server";
    const path = "/bin/typescript-language-server";
    let miss!: (path: null) => void;
    const probe = vi
      .mocked(editorCommands.lspProbe)
      .mockReturnValueOnce(
        new Promise((resolve) => {
          miss = resolve;
        }),
      )
      .mockResolvedValueOnce(path);
    const resolveRoot = vi
      .mocked(commands.lspResolveRoot)
      .mockResolvedValue(null);
    const { ui, setSettings } = mountEditors(initial === "already enabled");
    await vi.waitFor(() =>
      expect(probe).toHaveBeenCalledExactlyOnceWith(command, false),
    );
    if (initial === "already enabled") {
      miss(null);
      expect(listen).toHaveBeenCalledExactlyOnceWith(
        LSP_SERVER_FOUND,
        expect.any(Function),
      );
      const handle = vi.mocked(listen).mock.calls[0][1];
      handle({ event: LSP_SERVER_FOUND, id: 1, payload: "typescript" });
      flush();
    } else if (initial === "cached") {
      miss(null);
      await ui.findByRole("button", { name: "Install TypeScript LSP" });
    }
    setSettings((current) => ({
      ...current,
      lspActivation: { typescript: "enabled" },
    }));
    flush();
    await vi.waitFor(() => expect(resolveRoot).toHaveBeenCalledTimes(2));
    const notify = vi.mocked(listen).mock.calls[0][1];
    notify({ event: LSP_SERVER_FOUND, id: 2, payload: "typescript" });
    flush();
    if (initial === "pending") {
      miss(null);
      await vi.waitFor(() =>
        expect(probe.mock.settledResults[0].type).toBe("fulfilled"),
      );
    }
    setSettings((current) => ({ ...current, lspActivation: {} }));
    flush();
    await ui.findByRole("button", { name: "Enable TypeScript LSP" });
    expect(probe.mock.calls).toEqual([
      [command, false],
      [command, true],
    ]);
  },
);

it.each(["found", "missing", "disabled", "switch away"] as const)(
  "enables a server while the editor is rechecking it (%s)",
  async (result) => {
    const command = "typescript-language-server";
    const path = "/bin/typescript-language-server";
    let finish!: (value: string | null) => void;
    const pending = new Promise<string | null>((resolve) => {
      finish = resolve;
    });
    const probe = vi
      .mocked(editorCommands.lspProbe)
      .mockResolvedValueOnce(null)
      .mockReturnValueOnce(pending)
      .mockResolvedValue(path);
    const resolveRoot = vi
      .mocked(commands.lspResolveRoot)
      .mockResolvedValue(null);
    const { ui, setSettings, setEnvironment } = mountEditors();
    fireEvent.click(
      await ui.findByRole("button", { name: "Install TypeScript LSP" }),
    );
    fireEvent.click(await screen.findByRole("button", { name: "Check again" }));
    await vi.waitFor(() => expect(probe).toHaveBeenCalledTimes(2));
    setSettings((s) => ({ ...s, lspActivation: { typescript: "enabled" } }));
    flush();
    await vi.waitFor(() => expect(listen).toHaveBeenCalledTimes(1));
    expect(resolveRoot).not.toHaveBeenCalled();
    if (result === "disabled") {
      setSettings((s) => ({
        ...s,
        lspActivation: { typescript: "dismissed" },
      }));
      flush();
    }
    if (result === "switch away") {
      setEnvironment({ kind: "wsl", distro: "fixture" });
      flush();
    }
    finish(result === "found" ? path : null);
    if (result === "switch away" || result === "disabled") {
      await vi.waitFor(() =>
        expect(probe.mock.settledResults[1].type).toBe("fulfilled"),
      );
      flush();
      expect(probe).toHaveBeenCalledTimes(2);
      expect(resolveRoot).not.toHaveBeenCalled();
      if (result === "disabled") return;
      setEnvironment({ kind: "local" });
      flush();
    }
    await vi.waitFor(() => expect(resolveRoot).toHaveBeenCalledTimes(2));
    expect(probe).toHaveBeenCalledTimes(result === "found" ? 2 : 3);
    expect(probe).toHaveBeenLastCalledWith(command, true);
  },
);

it.each(["enabled", "dismissed"] as const)(
  "rechecks a server on return from WSL only if still enabled (%s)",
  async (activation) => {
    const probe = vi
      .mocked(editorCommands.lspProbe)
      .mockResolvedValueOnce(null)
      .mockResolvedValue("/bin/typescript-language-server");
    const resolveRoot = vi
      .mocked(commands.lspResolveRoot)
      .mockResolvedValue(null);
    const { setEnvironment, setSettings } = mountEditors(true);
    await vi.waitFor(() => expect(probe).toHaveBeenCalledOnce());
    setEnvironment({ kind: "wsl", distro: "fixture" });
    flush();
    const notify = vi.mocked(listen).mock.calls[0][1];
    for (const id of [1, 2])
      notify({ event: LSP_SERVER_FOUND, id, payload: "typescript" });
    flush();
    await Promise.resolve();
    expect(probe).toHaveBeenCalledOnce();
    expect(resolveRoot).not.toHaveBeenCalled();
    if (activation === "dismissed") {
      setSettings((s) => ({ ...s, lspActivation: { typescript: activation } }));
      flush();
    }
    setEnvironment({ kind: "local" });
    flush();
    if (activation === "dismissed") {
      await Promise.resolve();
      expect(probe).toHaveBeenCalledOnce();
      expect(resolveRoot).not.toHaveBeenCalled();
      return;
    }
    await vi.waitFor(() => expect(resolveRoot).toHaveBeenCalledTimes(2));
    expect(resolveRoot.mock.calls.map(([path]) => path).sort()).toEqual([
      "/project/file1.ts",
      "/project/file2.ts",
    ]);
    expect(probe).toHaveBeenCalledTimes(2);
    expect(probe).toHaveBeenLastCalledWith("typescript-language-server", true);
  },
);

function mountRuntime() {
  let runtime!: NonNullable<ReturnType<typeof useLspRuntime>>;
  function Capture() {
    const value = useLspRuntime();
    if (!value) throw new Error("Missing LSP provider");
    runtime = value;
    return null;
  }
  const settings = {
    ...defaults,
    schemaVersion: 1,
    lspActivation: { typescript: "enabled" },
  } as Settings_Serialize;
  render(() => (
    <LspProvider native settings={settings} environment={{ kind: "local" }}>
      <Capture />
      <LspStatusPill filePath="/project/main.ts" />
    </LspProvider>
  ));
  flush();
  return runtime;
}

it.each(["found", "missing", "closed"])(
  "handles a Settings notification during a refresh (%s)",
  async (result) => {
    const command = "typescript-language-server";
    const path = "/bin/typescript-language-server";
    const { detect, load, status } = mountRuntime();
    await load();
    let finish!: (value: string | null) => void;
    const probe = vi
      .mocked(editorCommands.lspProbe)
      .mockReturnValueOnce(
        new Promise((resolve) => {
          finish = resolve;
        }),
      )
      .mockResolvedValueOnce(path);
    const refresh = detect(command, true);
    const notify = vi.mocked(listen).mock.calls[0][1];
    for (const id of [1, 2])
      notify({ event: LSP_SERVER_FOUND, id, payload: "typescript" });
    flush();
    expect(status.generations.typescript).toBeUndefined();
    if (result === "closed") cleanup();
    finish(result === "found" ? path : null);
    await refresh;
    await Promise.resolve();
    flush();
    expect(probe).toHaveBeenCalledOnce();
    expect(status.generations.typescript).toBe(
      result === "missing" ? 1 : undefined,
    );
    if (result === "closed") return;
    await expect(
      Promise.all([detect(command), detect(command)]),
    ).resolves.toEqual([path, path]);
    expect(probe).toHaveBeenCalledTimes(result === "missing" ? 2 : 1);
    expect(probe).toHaveBeenLastCalledWith(command, true);
  },
);

it("unsubscribes if a listener finishes registering after the editor closes", async () => {
  let register!: (stop: () => void) => void;
  vi.mocked(listen).mockReturnValueOnce(
    new Promise((resolve) => {
      register = resolve;
    }),
  );
  mountEditors(true);
  await vi.waitFor(() => expect(listen).toHaveBeenCalledOnce());
  cleanup();
  const stop = vi.fn();
  register(stop);
  await vi.waitFor(() => expect(stop).toHaveBeenCalledOnce());
  expect(editorCommands.lspProbe).not.toHaveBeenCalled();
});

it("shares ongoing probes and caches both missing and detected servers until a recheck", async () => {
  const warn = vi.spyOn(console, "warn");
  const { detect } = mountRuntime();
  const probe = vi
    .mocked(editorCommands.lspProbe)
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce("/bin/gopls");
  expect(await Promise.all([detect("gopls"), detect("gopls")])).toEqual([
    null,
    null,
  ]);
  flush();
  await expect(detect("gopls")).resolves.toBeNull();
  expect(probe).toHaveBeenCalledOnce();
  await expect(detect("gopls", true)).resolves.toBe("/bin/gopls");
  flush();
  await expect(detect("gopls")).resolves.toBe("/bin/gopls");
  expect(probe.mock.calls).toEqual([
    ["gopls", false],
    ["gopls", true],
  ]);
  expect(warn.mock.calls.flat().map(String).join(" ")).not.toMatch(
    /STRICT_READ_UNTRACKED|untracked reactive read/i,
  );
});

it("updates the active session without requesting a restart during quiet cleanup", async () => {
  const { load, status } = mountRuntime();
  const service = await load();
  expect(await load()).toBe(service);
  expect(createLspSessionController).toHaveBeenCalledOnce();
  const [{ runtime }] = vi.mocked(createLspSessionController).mock.calls[0];
  const session = {
    key: "typescript\u0000/project",
    presetId: "typescript",
    root: "/project",
  };
  runtime.upsertSession({ ...session, status: "starting" });
  flush();
  expect(screen.getByTitle("Language server starting")).toBeTruthy();
  runtime.upsertSession({ ...session, status: "running" });
  flush();
  expect(screen.getByTitle("Language server active")).toBeTruthy();
  expect(Object.keys(status.sessions)).toEqual([session.key]);
  runtime.removeSessionQuiet(session.key);
  flush();
  expect(screen.queryByTitle("Language server active")).toBeNull();
  expect(status.generations.typescript).toBeUndefined();
  runtime.upsertSession({ ...session, status: "running" });
  runtime.removeSession(session.key, session.presetId);
  flush();
  expect(status.sessions[session.key]).toBeUndefined();
  expect(status.generations.typescript).toBe(1);
});

it("clears only the restarted server's failure and advances its generation", async () => {
  const { load, status } = mountRuntime();
  const service = await load();
  const [{ runtime }] = vi.mocked(createLspSessionController).mock.calls[0];
  runtime.setFailed("typescript", "Server exited");
  runtime.setFailed("rust-analyzer", "Other session");
  runtime.bumpGeneration("rust-analyzer");
  runtime.bumpGeneration("typescript");
  flush();
  expect(screen.getByTitle("Language server stopped")).toBeTruthy();
  await service.restartPresetSessions("typescript");
  flush();
  expect(screen.queryByTitle("Language server stopped")).toBeNull();
  expect(status.failures.typescript).toBeUndefined();
  expect(status.failures["rust-analyzer"]).toBe("Other session");
  expect(status.generations.typescript).toBe(2);
  expect(status.generations["rust-analyzer"]).toBe(1);
});
