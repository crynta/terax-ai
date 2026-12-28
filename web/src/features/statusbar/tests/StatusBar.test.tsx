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
  const onAsk = vi.fn();
  const [status, setStatus] = createSignal<{ label: string }>();
  const view = render(() => (
    <StatusBar
      cwd={cwd()}
      home="/home/dev"
      onCd={onCd}
      onAsk={onAsk}
      askStatus={status()}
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
  const src = await screen.findByRole("menuitem", { name: "src" });
  expect(native.listSubdirs).toHaveBeenCalledWith("/home/dev/project", true, {
    kind: "wsl",
    distro: "Debian",
  });
  fireEvent.keyDown(screen.getByRole("menu"), { key: "ArrowDown" });
  expect(document.activeElement).toBe(src);
  fireEvent.keyDown(src, { key: "Escape" });
  flush();
  expect(screen.queryByRole("menu")).toBeNull();
  expect(document.activeElement).toBe(project);
  project.click();
  flush();
  (await screen.findByRole("menuitem", { name: "src" })).click();
  flush();
  expect(onCd).toHaveBeenCalledWith("/home/dev/project/src");
  expect(view.getByRole("button", { name: "project" })).toBeDefined();
  setCwd("/home/dev/project/src");
  setPrivateActive(false);
  flush();
  expect(view.getByRole("button", { name: "src" })).toBeDefined();
  expect(view.queryByText("Private: hidden from AI")).toBeNull();
  const ask = view.getByRole("button", { name: "Ask Terax" });
  expect(ask.getAttribute("aria-expanded")).toBe("false");
  ask.click();
  expect(onAsk).toHaveBeenCalledOnce();
  setStatus({ label: "Awaiting approval" });
  flush();
  expect(ask.textContent).toBe("Ask TeraxAwaiting approval");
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
      onAsk={vi.fn()}
      onWorkspaceChange={onWorkspaceChange}
    />
  ));
  expect(native.wslListDistros).not.toHaveBeenCalled();
  (await view.findByRole("button", { name: "Workspace environment" })).click();
  flush();
  (await screen.findByRole("menuitem", { name: "WSL: Debian" })).click();
  expect(onWorkspaceChange).toHaveBeenCalledWith({
    kind: "wsl",
    distro: "Debian",
  });
});
