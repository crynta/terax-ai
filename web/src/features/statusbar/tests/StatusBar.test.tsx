import { StatusBar } from "@/features/statusbar/StatusBar";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({
  listSubdirs: vi.fn(),
  wslListDistros: vi.fn(),
}));
vi.mock("@/core/commands", () => ({ commands: native }));
vi.mock("@/core/platform", () => ({ IS_WINDOWS: true }));

afterEach(cleanup);

it("loads native subfolders for the active workspace and keeps the path topic authoritative", async () => {
  native.listSubdirs.mockResolvedValue(["src"]);
  const [cwd, setCwd] = createSignal("/home/dev/project");
  const [privateActive, setPrivateActive] = createSignal(true);
  const onCd = vi.fn();
  const onOpenAi = vi.fn();
  const view = render(() => (
    <StatusBar
      cwd={cwd()}
      home="/home/dev"
      onCd={onCd}
      onOpenAi={onOpenAi}
      privateActive={privateActive()}
      showHidden
      environment={{ kind: "wsl", distro: "Debian" }}
      diagnostics={{ errors: 1, warnings: 2 }}
    />
  ));
  expect(await view.findByText("Private: hidden from AI")).toBeDefined();
  expect(view.getByText("1")).toBeDefined();
  expect(view.getByText("2")).toBeDefined();
  expect(native.listSubdirs).not.toHaveBeenCalled();
  view.getByRole("button", { name: "Home" }).click();
  expect(onCd).toHaveBeenCalledWith("/home/dev");
  const project = view.getByRole("button", { name: "project" });
  project.click();
  flush();
  await vi.waitFor(() =>
    expect(native.listSubdirs).toHaveBeenCalledWith("/home/dev/project", true, {
      kind: "wsl",
      distro: "Debian",
    }),
  );
  const src = await screen.findByRole("menuitem", { name: "src" });
  const menu = screen.getByRole("menu");
  await vi.waitFor(() => expect(document.activeElement).toBe(menu));
  fireEvent.keyDown(menu, { key: "ArrowDown" });
  flush();
  await vi.waitFor(() => expect(document.activeElement).toBe(src));
  fireEvent.keyUp(src, { key: "ArrowDown" });
  fireEvent.keyDown(src, { key: "Escape" });
  flush();
  await vi.waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  await vi.waitFor(() => expect(document.activeElement).toBe(project));
  project.click();
  flush();
  fireEvent.keyDown(await screen.findByRole("menuitem", { name: "src" }), {
    key: "Enter",
  });
  flush();
  expect(onCd).toHaveBeenCalledWith("/home/dev/project/src");
  expect(view.getByRole("button", { name: "project" })).toBeDefined();
  setCwd("/home/dev/project/src");
  setPrivateActive(false);
  flush();
  expect(view.getByRole("button", { name: "src" })).toBeDefined();
  expect(view.queryByText("Private: hidden from AI")).toBeNull();
  view.getByRole("button", { name: "Open AI agent" }).click();
  expect(onOpenAi).toHaveBeenCalledOnce();
});

it("queries WSL distros on demand and routes workspace selection through the supplied action", async () => {
  native.wslListDistros.mockResolvedValue([{ name: "Debian" }]);
  const onWorkspaceChange = vi.fn();
  const view = render(() => (
    <StatusBar
      cwd={null}
      home={null}
      privateActive={false}
      onCd={vi.fn()}
      onOpenAi={vi.fn()}
      onWorkspaceChange={onWorkspaceChange}
    />
  ));
  expect(native.wslListDistros).not.toHaveBeenCalled();
  view.getByRole("button", { name: "Workspace environment" }).click();
  flush();
  const distro = await screen.findByRole("menuitem", { name: "WSL: Debian" });
  expect(screen.getAllByRole("separator")).toHaveLength(2);
  fireEvent.pointerUp(distro, { button: 0, pointerType: "mouse" });
  expect(onWorkspaceChange).toHaveBeenCalledWith({
    kind: "wsl",
    distro: "Debian",
  });
});
