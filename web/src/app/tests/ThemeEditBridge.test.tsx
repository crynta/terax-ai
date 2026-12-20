import type {
  SpaceView_Serialize,
  WorkspaceView_Serialize,
} from "@/core/commands";
import { THEME_EDIT_EVENT } from "@/core/themeEditRequest";
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { installThemeEditing } from "../theme-editing/themeEditBridge";

const mocks = vi.hoisted(() => ({
  callbacks: new Map<string, (event: { payload: unknown }) => void>(),
  stop: vi.fn(),
  focus: vi.fn(),
  commands: {
    fsCanonicalize: vi.fn(),
    fsCreateDir: vi.fn(),
    fsStat: vi.fn(),
    fsReadFile: vi.fn(),
    fsWriteFile: vi.fn(),
    themesCustomGet: vi.fn(),
    themesCustomSave: vi.fn(),
    settingsUpdate: vi.fn(),
    workspaceCommand: vi.fn(),
  },
}));
vi.mock("@/core/commands", () => ({ commands: mocks.commands }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (
    event: string,
    callback: (event: { payload: unknown }) => void,
  ) => {
    mocks.callbacks.set(event, callback);
    return () => {
      mocks.callbacks.delete(event);
      mocks.stop(event);
    };
  },
}));
vi.mock("@tauri-apps/api/path", () => ({
  appConfigDir: async () => "/terax/config",
  join: async (...parts: string[]) => parts.join("/"),
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ setFocus: mocks.focus }),
}));

const { commands } = mocks;
const dir = "/terax/config/themes";
const custom = {
  id: "custom-1",
  name: "Custom",
  variants: { dark: { colors: { primary: "#123456" } } },
};
const path = `${dir}/${custom.id}.terax-theme`;

beforeEach(() => {
  vi.resetAllMocks();
  const files = new Set([path]);
  commands.fsStat.mockImplementation(async (file) => {
    if (file === dir) return { kind: "dir" };
    if (files.has(file)) return { kind: "file" };
    throw new Error("file missing");
  });
  commands.fsCanonicalize.mockImplementation(async (file) => file);
  commands.fsWriteFile.mockImplementation(async (file) => files.add(file));
  commands.themesCustomGet.mockImplementation(async (id) =>
    id === custom.id ? custom : null,
  );
});
afterEach(cleanup);

const localWorkspace: WorkspaceView_Serialize = {
  activeId: "local-space",
  spaceMru: ["local-space"],
  spaces: [
    {
      id: "local-space",
      name: "Local",
      root: null,
      env: { kind: "local" },
      createdAt: null,
      updatedAt: null,
    },
  ],
};

function mount(workspace = localWorkspace, space?: SpaceView_Serialize) {
  const errors = vi.fn();
  const view = render(() => {
    installThemeEditing({
      native: true,
      workspace: () => workspace,
      space: () => space,
      reportError: errors,
    });
    return null;
  });
  return { ...view, errors };
}

function emit(event: string, payload: unknown) {
  const callback = mocks.callbacks.get(event);
  if (!callback) throw new Error(`Listener missing for ${event}`);
  callback({ payload });
}

it("deduplicates in-flight create requests and opens a pinned local theme tab", async () => {
  const remoteWorkspace: WorkspaceView_Serialize = {
    ...localWorkspace,
    activeId: "wsl-space",
    spaces: [
      ...localWorkspace.spaces,
      {
        id: "wsl-space",
        name: "Linux",
        root: "/home",
        env: { kind: "wsl", distro: "Ubuntu" },
        createdAt: null,
        updatedAt: null,
      },
    ],
  };
  const view = mount(remoteWorkspace);
  emit(THEME_EDIT_EVENT, { action: "create" });
  emit(THEME_EDIT_EVENT, { action: "create" });
  await vi.waitFor(() => expect(mocks.focus).toHaveBeenCalledOnce());
  expect(commands.themesCustomSave).toHaveBeenCalledExactlyOnceWith(
    expect.objectContaining({
      id: expect.stringMatching(/^my-theme-/),
      name: "My Theme",
    }),
    true,
  );
  const id = commands.themesCustomSave.mock.calls[0][0].id as string;
  expect(commands.fsWriteFile).toHaveBeenCalledExactlyOnceWith(
    `${dir}/${id}.terax-theme`,
    expect.stringContaining(id),
    null,
    "theme",
  );
  expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
    kind: "openTab",
    spaceId: "local-space",
    activate: true,
    tab: { kind: "editor", path: `${dir}/${id}.terax-theme`, pin: true },
  });
  expect(commands.settingsUpdate).toHaveBeenCalledExactlyOnceWith(
    { themeId: id },
    null,
  );
  view.unmount();
  expect(mocks.stop.mock.calls).toEqual([
    [THEME_EDIT_EVENT],
    ["fs:file-written"],
  ]);
});

it("round trips a newly written starter theme through an editor save", async () => {
  const { errors } = mount();
  emit(THEME_EDIT_EVENT, { action: "create" });
  await vi.waitFor(() => expect(mocks.focus).toHaveBeenCalledOnce());
  const [file, content] = commands.fsWriteFile.mock.calls[0];
  const [starter] = commands.themesCustomSave.mock.calls[0];
  expect(JSON.parse(content)).toEqual(starter);
  commands.themesCustomGet.mockResolvedValueOnce(starter);
  commands.fsReadFile.mockResolvedValueOnce({ kind: "text", content });
  emit("fs:file-written", { source: "editor", path: file });
  await vi.waitFor(() =>
    expect(commands.themesCustomSave.mock.calls).toEqual([
      [starter, true],
      [starter, null],
    ]),
  );
  expect(commands.fsWriteFile).toHaveBeenCalledOnce();
  expect(commands.fsReadFile).toHaveBeenCalledExactlyOnceWith(file, null, null);
  expect(errors).not.toHaveBeenCalled();
});

it("reads the next editor save after a pending theme update fails", async () => {
  const { errors } = mount();
  const failure = new Error("Could not save theme");
  let reject!: (error: Error) => void;
  commands.themesCustomSave.mockImplementationOnce(
    () =>
      new Promise<never>((_, fail) => {
        reject = fail;
      }),
  );
  for (const name of ["First", "Second"]) {
    commands.fsReadFile.mockResolvedValueOnce({
      kind: "text",
      content: JSON.stringify({ ...custom, name }),
    });
    emit("fs:file-written", { source: "editor", path });
  }

  await vi.waitFor(() =>
    expect(commands.themesCustomSave).toHaveBeenCalledOnce(),
  );
  expect(commands.fsReadFile).toHaveBeenCalledOnce();
  reject(failure);
  await vi.waitFor(() =>
    expect(commands.themesCustomSave).toHaveBeenCalledTimes(2),
  );
  expect(errors).toHaveBeenCalledExactlyOnceWith(failure);
  expect(
    commands.themesCustomSave.mock.calls.map(([theme]) => theme.name),
  ).toEqual(["First", "Second"]);
});

it.each([
  ["a binary file", { kind: "binary", size: 15 }],
  ["broken JSON", { kind: "text", content: "{" }],
  [
    "invalid variants",
    { kind: "text", content: JSON.stringify({ ...custom, variants: {} }) },
  ],
])(
  "keeps the previous theme and accepts the next save after %s",
  async (_, file) => {
    const { errors } = mount();
    const fixed = { ...custom, name: "Repaired" };
    commands.fsReadFile
      .mockResolvedValueOnce(file)
      .mockResolvedValueOnce({ kind: "text", content: JSON.stringify(fixed) });
    emit("fs:file-written", { source: "editor", path });
    emit("fs:file-written", { source: "editor", path });
    await vi.waitFor(() =>
      expect(commands.themesCustomSave).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ id: custom.id, name: fixed.name }),
        null,
      ),
    );
    expect(errors).toHaveBeenCalledOnce();
  },
);

it("focuses an open edit without rewriting it and ignores an untrusted request ID", async () => {
  mount(localWorkspace, {
    activeTabId: 1,
    tabMru: [1],
    tabs: [
      {
        id: 1,
        kind: "editor",
        path,
        title: "Custom",
        dirty: true,
        preview: false,
        cold: false,
        overrideLanguage: null,
      },
    ],
  });
  emit(THEME_EDIT_EVENT, { action: "edit", id: "../../outside" });
  emit(THEME_EDIT_EVENT, { action: "edit", id: custom.id });
  await vi.waitFor(() => expect(mocks.focus).toHaveBeenCalledOnce());
  expect(commands.themesCustomGet).toHaveBeenCalledExactlyOnceWith(custom.id);
  expect(commands.fsWriteFile).not.toHaveBeenCalled();
  expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
    kind: "openTab",
    spaceId: "local-space",
    activate: true,
    tab: { kind: "editor", path, pin: true },
  });
});

it("reingests only registered files from the themes folder after editor saves", async () => {
  const { errors } = mount();
  const edited = { ...custom, name: "Revised" };
  commands.fsReadFile.mockResolvedValue({
    kind: "text",
    content: JSON.stringify(edited),
  });
  emit("fs:file-written", {
    source: "editor",
    path: "/elsewhere/custom-1.terax-theme",
  });
  emit("fs:file-written", {
    source: "editor",
    path: `${dir}/unknown.terax-theme`,
  });
  emit("fs:file-written", { source: "theme", path });
  emit("fs:file-written", { source: "editor", path });
  await vi.waitFor(() =>
    expect(commands.themesCustomSave).toHaveBeenCalledExactlyOnceWith(
      {
        ...edited,
        variants: { dark: { ...edited.variants.dark, terminal: {} } },
      },
      null,
    ),
  );
  expect(commands.fsReadFile).toHaveBeenCalledExactlyOnceWith(path, null, null);
  expect(errors).not.toHaveBeenCalled();

  commands.fsReadFile.mockResolvedValue({
    kind: "text",
    content: JSON.stringify({ ...edited, id: "other-theme" }),
  });
  emit("fs:file-written", { source: "editor", path });
  await vi.waitFor(() =>
    expect(errors).toHaveBeenCalledWith(
      expect.objectContaining({
        message: "The theme ID must match its filename.",
      }),
    ),
  );
  expect(commands.themesCustomSave).toHaveBeenCalledTimes(1);

  commands.fsCanonicalize.mockImplementation(async (file) =>
    file === dir ? dir : "/outside/custom-1.terax-theme",
  );
  emit("fs:file-written", { source: "editor", path });
  await vi.waitFor(() =>
    expect(errors).toHaveBeenCalledWith(
      expect.objectContaining({
        message: expect.stringContaining("themes folder"),
      }),
    ),
  );
  expect(commands.fsReadFile).toHaveBeenCalledTimes(2);
});
