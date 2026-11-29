import {
  commands,
  type SpaceView_Serialize,
  type WorkspaceView_Serialize,
} from "@/core/commands";
import { validateTheme } from "@shared/modules/theme/validateTheme";
import { appConfigDir, join } from "@tauri-apps/api/path";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { starterTheme } from "./starterTheme";
import type { ThemeEditRequest } from "./themeEditBridge";

const canonical = (path: string) =>
  path.replaceAll("\\", "/").replace(/\/+$/, "");
const stat = (path: string) =>
  commands.fsStat(path, null, null).catch(() => undefined);
const configThemeDir = async () =>
  canonical(await join(await appConfigDir(), "themes"));
const themePath = (dir: string, id: string) => `${dir}/${id}.terax-theme`;

async function verifyDirectory(dir: string) {
  const result = await stat(dir);
  if (result?.kind !== "dir")
    throw new Error("The themes folder is not a local directory.");
}

async function ensureDirectory(dir: string) {
  if (!(await stat(dir))) {
    try {
      await commands.fsCreateDir(dir, null);
    } catch (error) {
      // A separate window can create the directory while this save starts.
      if (!(await stat(dir))) throw error;
    }
  }
  await verifyDirectory(dir);
}

async function verifyThemePath(dir: string, path: string) {
  const resolvedDir = canonical(await commands.fsCanonicalize(dir, null, null));
  const resolvedPath = canonical(
    await commands.fsCanonicalize(path, null, null),
  );
  const filename = path.slice(dir.length + 1);
  if (
    resolvedPath !== `${resolvedDir}/${filename}` ||
    (await stat(path))?.kind !== "file"
  )
    throw new Error(
      "The theme path must identify a file in the themes folder.",
    );
}

export async function openThemeEditor(
  request: ThemeEditRequest,
  workspace: () => WorkspaceView_Serialize | undefined,
  activeSpace: () => SpaceView_Serialize | undefined,
) {
  const view = workspace();
  const local = view?.spaces.filter((space) => space.env.kind === "local");
  const space = local?.find(({ id }) => id === view?.activeId) ?? local?.[0];
  if (!space) throw new Error("Open a local space to edit a custom theme.");

  const theme =
    request.action === "create"
      ? starterTheme()
      : await commands.themesCustomGet(request.id);
  if (!theme || (request.action === "edit" && theme.id !== request.id))
    throw new Error("The custom theme could not be found.");

  const dir = await configThemeDir();
  const path = themePath(dir, theme.id);
  await ensureDirectory(dir);
  const existing = await stat(path);
  if (existing) {
    await verifyThemePath(dir, path);
    if (request.action === "create")
      throw new Error("The custom theme file already exists.");
  }
  const activeTabs =
    workspace()?.activeId === space.id ? activeSpace()?.tabs : undefined;
  const unopened = activeTabs?.every(
    (tab) => tab.kind !== "editor" || canonical(tab.path) !== path,
  );
  if (!existing || unopened) {
    await commands.fsWriteFile(
      path,
      JSON.stringify(theme, null, 2),
      null,
      "theme",
    );
    if (!existing) await verifyThemePath(dir, path);
  }
  if (request.action === "create") await commands.themesCustomSave(theme, true);
  await commands.workspaceCommand({
    kind: "openTab",
    spaceId: space.id,
    activate: true,
    tab: { kind: "editor", path, pin: true },
  });
  await commands.settingsUpdate({ themeId: theme.id }, null);
  await getCurrentWindow().setFocus();
}

export async function ingestThemeFile(eventPath: string, id: string) {
  const dir = await configThemeDir();
  const path = themePath(dir, id);
  if (canonical(eventPath) !== path) return;
  if (!(await commands.themesCustomGet(id))) return;
  await verifyDirectory(dir);
  await verifyThemePath(dir, path);
  const file = await commands.fsReadFile(path, null, null);
  if (file.kind !== "text")
    throw new Error("A custom theme must be a JSON text file.");
  const result = validateTheme(JSON.parse(file.content));
  if (!result.ok) throw new Error(result.error);
  if (result.theme.id !== id)
    throw new Error("The theme ID must match its filename.");
  await commands.themesCustomSave(result.theme, null);
}
