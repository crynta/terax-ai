import type { Settings_Serialize } from "@/core/commands";
import { ThemeProvider, useTheme } from "@/features/theme/ThemeProvider";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { SettingsProvider } from "../form";
import { AppearanceSection } from "../AppearanceSection";

const ipc = vi.hoisted(() => ({
  useTopic: vi.fn(),
  settingsUpdate: vi.fn(),
  themesCustomSave: vi.fn(),
  themesCustomDelete: vi.fn(),
  fsDelete: vi.fn(),
  fsStat: vi.fn(),
  windowBackdropKind: vi.fn(),
  emit: vi.fn(),
  close: vi.fn(),
  importBgImageFromFile: vi.fn(),
  deleteBgImage: vi.fn(),
  getBgImage: vi.fn(),
}));
vi.mock("@/core/state", () => ({ useTopic: ipc.useTopic }));
vi.mock("@/core/commands", () => ({ commands: ipc }));
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  isTauri: () => true,
}));
vi.mock("@tauri-apps/api/event", () => ({ emit: ipc.emit }));
vi.mock("@tauri-apps/api/window", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/window")>()),
  getCurrentWindow: () => ({ close: ipc.close }),
}));
vi.mock("@tauri-apps/api/path", () => ({
  appConfigDir: async () => "/terax/config",
  join: async (...parts: string[]) => parts.join("/"),
}));
vi.mock("@/features/theme/bgImageStore", () => ipc);

beforeEach(() => {
  vi.resetAllMocks();
  ipc.windowBackdropKind.mockResolvedValue("mica");
  ipc.settingsUpdate.mockResolvedValue(undefined);
  ipc.fsStat.mockImplementation(async (path: string) => ({
    kind: path.endsWith("/themes") ? "dir" : "file",
  }));
  ipc.emit.mockResolvedValue(undefined);
  ipc.close.mockResolvedValue(undefined);
  ipc.importBgImageFromFile.mockResolvedValue({ id: "new-image" });
  ipc.deleteBgImage.mockResolvedValue(undefined);
  ipc.getBgImage.mockResolvedValue(null);
  vi.stubGlobal("matchMedia", () =>
    Object.assign(new EventTarget(), { matches: true }),
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  localStorage.clear();
  document.documentElement.className = "";
});

const customTheme = {
  id: "my-custom",
  name: "My custom theme",
  variants: { dark: { colors: { primary: "#f38e18" } } },
};

type Appearance = Pick<
  Settings_Serialize,
  | "theme"
  | "themeId"
  | "backgroundKind"
  | "backgroundImageId"
  | "backgroundOpacity"
  | "backgroundBlur"
  | "windowVibrancy"
  | "editorTheme"
>;

function mount(prefs: Partial<Appearance> = {}) {
  const [snapshot, setSnapshot] = createSignal<Appearance>({
    theme: "dark",
    themeId: customTheme.id,
    editorTheme: "auto",
    windowVibrancy: false,
    backgroundKind: "none",
    backgroundImageId: null,
    backgroundOpacity: 0.5,
    backgroundBlur: 0,
    ...prefs,
  });
  const [visible, setVisible] = createSignal(true);
  ipc.useTopic.mockImplementation((name) => ({
    get value() {
      return name === "settings" ? snapshot() : [customTheme];
    },
  }));
  function Probe() {
    const theme = useTheme();
    return <output aria-label="Active theme">{theme.activeTheme.id}</output>;
  }
  const view = render(() => (
    <ThemeProvider>
      <Probe />
      <SettingsProvider>
        {visible() ? <AppearanceSection /> : null}
      </SettingsProvider>
    </ThemeProvider>
  ));
  return { ...view, setSnapshot, setVisible };
}

it("previews on hover, reverts on exit and unmount, and saves on click", async () => {
  const view = mount();
  const active = view.getByLabelText("Active theme");
  expect(active.textContent).toBe(customTheme.id);
  const nord = view.getByRole("button", { name: /^Nord/ });
  fireEvent.pointerEnter(nord, { pointerType: "mouse" });
  flush();
  expect(active.textContent).toBe("nord");
  expect(ipc.settingsUpdate).not.toHaveBeenCalled();
  fireEvent.pointerLeave(nord, { pointerType: "mouse" });
  flush();
  expect(active.textContent).toBe(customTheme.id);
  fireEvent.click(nord);
  expect(ipc.settingsUpdate).toHaveBeenCalledWith({ themeId: "nord" }, null);
  fireEvent.pointerEnter(nord, { pointerType: "mouse" });
  flush();
  view.setVisible(false);
  flush();
  expect(active.textContent).toBe(customTheme.id);
});

it("imports a theme through Rust and shows the native validation error", async () => {
  const view = mount();
  const file = new File([JSON.stringify(customTheme)], "custom.terax-theme", {
    type: "application/json",
  });
  const input = view.getByLabelText("Theme files");
  ipc.themesCustomSave.mockRejectedValueOnce("Invalid colour");
  fireEvent.change(input, { target: { files: [file] } });
  expect((await view.findByRole("alert")).textContent).toContain(
    "custom.terax-theme: Invalid colour",
  );
  expect(ipc.settingsUpdate).not.toHaveBeenCalled();
  ipc.themesCustomSave.mockResolvedValue(undefined);
  fireEvent.change(input, { target: { files: [file] } });
  await vi.waitFor(() =>
    expect(ipc.settingsUpdate).toHaveBeenLastCalledWith(
      { themeId: customTheme.id },
      null,
    ),
  );
  expect(ipc.themesCustomSave).toHaveBeenLastCalledWith(
    expect.objectContaining({ id: customTheme.id }),
    true,
  );
});

it("hands theme editing off before closing and removes an active custom theme", async () => {
  const view = mount();
  let deliver!: () => void;
  ipc.emit.mockImplementationOnce(
    () =>
      new Promise<void>((resolve) => {
        deliver = resolve;
      }),
  );
  fireEvent.click(view.getByRole("button", { name: "Create" }));
  expect(ipc.emit).toHaveBeenCalledWith("terax://theme-edit", {
    action: "create",
  });
  expect(ipc.close).not.toHaveBeenCalled();
  deliver();
  await vi.waitFor(() => expect(ipc.close).toHaveBeenCalledTimes(1));

  fireEvent.click(view.getByRole("button", { name: "Edit My custom theme" }));
  expect(ipc.emit).toHaveBeenLastCalledWith("terax://theme-edit", {
    action: "edit",
    id: customTheme.id,
  });
  await vi.waitFor(() => expect(ipc.close).toHaveBeenCalledTimes(2));

  fireEvent.click(view.getByRole("button", { name: "Remove My custom theme" }));
  expect(ipc.settingsUpdate).toHaveBeenLastCalledWith(
    { themeId: "terax-default" },
    null,
  );
  await vi.waitFor(() =>
    expect(ipc.themesCustomDelete).toHaveBeenCalledWith(customTheme.id),
  );
  await vi.waitFor(() =>
    expect(ipc.fsDelete).toHaveBeenCalledWith(
      "/terax/config/themes/my-custom.terax-theme",
      null,
    ),
  );
});

it("keeps settings open for a retry if sending the edit request fails", async () => {
  const view = mount();
  const edit = view.getByRole("button", { name: "Edit My custom theme" });
  ipc.emit.mockRejectedValueOnce(new Error("window unavailable"));
  edit.click();
  edit.click();
  flush();
  await vi.waitFor(() => expect(edit.hasAttribute("disabled")).toBe(false));
  expect(ipc.emit).toHaveBeenCalledOnce();
  expect(ipc.close).not.toHaveBeenCalled();
  fireEvent.click(edit);
  await vi.waitFor(() => expect(ipc.close).toHaveBeenCalledOnce());
  expect(ipc.emit).toHaveBeenCalledTimes(2);
});

it("keeps the local theme file when the native delete fails", async () => {
  const view = mount({ themeId: "terax-default" });
  const remove = view.getByRole("button", { name: "Remove My custom theme" });
  ipc.themesCustomDelete.mockRejectedValueOnce(new Error("save failed"));
  remove.click();
  remove.click();
  flush();
  await vi.waitFor(() => expect(remove.hasAttribute("disabled")).toBe(false));
  expect(ipc.themesCustomDelete).toHaveBeenCalledExactlyOnceWith(
    customTheme.id,
  );
  expect(ipc.fsDelete).not.toHaveBeenCalled();

  remove.click();
  await vi.waitFor(() => expect(ipc.fsDelete).toHaveBeenCalledOnce());
  expect(ipc.themesCustomDelete).toHaveBeenCalledTimes(2);
});

it("imports a theme once if a drop follows the file selection immediately", async () => {
  const view = mount();
  const file = new File([JSON.stringify(customTheme)], "custom.terax-theme");
  const input = view.getByLabelText("Theme files");
  Object.defineProperty(input, "files", { value: [file] });
  input.dispatchEvent(new Event("change", { bubbles: true }));
  fireEvent.drop(input, { dataTransfer: { files: [file] } });
  await vi.waitFor(() => expect(ipc.settingsUpdate).toHaveBeenCalledOnce());
  expect(ipc.themesCustomSave).toHaveBeenCalledOnce();
});

it.each(["missing", "a directory"])(
  "removes an imported theme without deleting a path that is %s",
  async (kind) => {
    const view = mount({ themeId: "terax-default" });
    const remove = view.getByRole("button", { name: "Remove My custom theme" });
    ipc.fsStat.mockResolvedValueOnce({ kind: "dir" });
    if (kind === "missing")
      ipc.fsStat.mockRejectedValueOnce(new Error("missing"));
    else ipc.fsStat.mockResolvedValueOnce({ kind: "dir" });
    fireEvent.click(remove);
    flush();
    await vi.waitFor(() => expect(remove.hasAttribute("disabled")).toBe(false));
    expect(ipc.themesCustomDelete).toHaveBeenCalledWith(customTheme.id);
    expect(ipc.fsStat).toHaveBeenLastCalledWith(
      "/terax/config/themes/my-custom.terax-theme",
      null,
      null,
    );
    expect(ipc.fsDelete).not.toHaveBeenCalled();
  },
);

it("renders appearance preferences and updates image settings atomically", async () => {
  const view = mount({
    backgroundKind: "image",
    backgroundImageId: "old-image",
    backgroundBlur: 12,
  });
  const backdrop = await view.findByRole("switch", {
    name: "See-through window frame",
  });
  fireEvent.click(backdrop);
  expect(ipc.settingsUpdate).toHaveBeenLastCalledWith(
    { windowVibrancy: true },
    null,
  );
  const editor = view.getByRole("button", { name: /Code colors/ });
  fireEvent.keyDown(editor, { key: "Enter" });
  await vi.dynamicImportSettled();
  expect(
    (await screen.findByRole("option", { name: "GitHub Light" })).getAttribute(
      "aria-disabled",
    ),
  ).toBe("true");
  fireEvent.click(screen.getByRole("option", { name: "Nord" }));
  await vi.waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
  expect(ipc.settingsUpdate).toHaveBeenLastCalledWith(
    { editorTheme: "nord" },
    null,
  );
  const blur = view.getByRole("slider", { name: "Blur" }) as HTMLInputElement;
  expect(blur.value).toBe("12");
  fireEvent.input(blur, { target: { value: "9" } });
  expect(ipc.settingsUpdate).toHaveBeenLastCalledWith(
    { backgroundBlur: 9 },
    null,
  );
  const image = new File(["image"], "image.png", { type: "image/png" });
  fireEvent.change(view.getByLabelText("Background image"), {
    target: { files: [image] },
  });
  await vi.waitFor(() =>
    expect(ipc.settingsUpdate).toHaveBeenLastCalledWith(
      {
        backgroundKind: "image",
        backgroundImageId: "new-image",
      },
      true,
    ),
  );
  expect(ipc.deleteBgImage).toHaveBeenCalledWith("old-image");
});

it("accepts another image after cleanup aborts and ignores overlapping changes", async () => {
  const view = mount({
    backgroundKind: "image",
    backgroundImageId: "old-image",
  });
  let abort!: () => void;
  ipc.deleteBgImage.mockReturnValueOnce(
    new Promise<never>((_, reject) => {
      abort = () => reject(new DOMException("cleanup", "AbortError"));
    }),
  );
  const choose = view.getByRole<HTMLButtonElement>("button", {
    name: "Replace",
  });
  const input = view.getByLabelText("Background image");
  const select = (name: string) =>
    fireEvent.change(input, {
      target: { files: [new File(["image"], name, { type: "image/png" })] },
    });
  select("first.png");
  fireEvent.drop(input, {
    dataTransfer: {
      files: [new File(["other"], "duplicate.png", { type: "image/png" })],
    },
  });
  await vi.waitFor(() =>
    expect(ipc.deleteBgImage).toHaveBeenCalledWith("old-image"),
  );
  expect(ipc.importBgImageFromFile).toHaveBeenCalledTimes(1);
  expect(choose.disabled).toBe(true);
  view.setSnapshot((current) => ({
    ...current,
    backgroundImageId: "new-image",
  }));
  flush();
  abort();
  await vi.waitFor(() => expect(choose.disabled).toBe(false));
  ipc.importBgImageFromFile.mockResolvedValueOnce({ id: "next-image" });
  select("next.png");
  await vi.waitFor(() =>
    expect(ipc.deleteBgImage).toHaveBeenLastCalledWith("new-image"),
  );
  expect(ipc.settingsUpdate.mock.calls).toEqual([
    [{ backgroundKind: "image", backgroundImageId: "new-image" }, true],
    [{ backgroundKind: "image", backgroundImageId: "next-image" }, true],
  ]);
  expect(choose.disabled).toBe(false);
  expect(view.queryByRole("alert")).toBeNull();
});
