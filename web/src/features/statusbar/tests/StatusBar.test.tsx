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
  expect(ask.getAttribute("aria-label")).toBe("Ask Terax, Awaiting approval");
});

it("opens the folder menu with its folders in it, or after a moment without", async () => {
  let answer: (folders: string[]) => void = () => {};
  native.listSubdirs.mockImplementation(
    () =>
      new Promise((resolve) => {
        answer = resolve;
      }),
  );
  const view = render(() => (
    <StatusBar
      cwd="/work/project"
      home="/home/dev"
      onCd={vi.fn()}
      onAsk={vi.fn()}
      privateActive={false}
    />
  ));
  const project = view.getByRole("button", { name: "project" });
  project.click();
  flush();
  expect(screen.queryByRole("menu")).toBeNull();
  answer(["docs", "src"]);
  await screen.findByRole("menu");
  expect(screen.getAllByRole("menuitem")).toHaveLength(2);
  fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
  flush();
  expect(screen.queryByRole("menu")).toBeNull();

  fireEvent.keyDown(project, { key: "Enter" });
  expect((await screen.findByRole("status")).textContent).toBe("Loading…");
  answer([]);
  await vi.waitFor(() => {
    flush();
    expect(screen.getByRole("status").textContent).toBe("No subfolders");
  });
});

it("offers no folders of a place that is gone, and none after Escape", async () => {
  const answers: ((folders: string[]) => void)[] = [];
  native.listSubdirs.mockImplementation(
    () => new Promise((resolve) => answers.push(resolve)),
  );
  const [cwd, setCwd] = createSignal("/work/project");
  const view = render(() => (
    <StatusBar
      cwd={cwd()}
      home="/home/dev"
      onCd={vi.fn()}
      onAsk={vi.fn()}
      privateActive={false}
    />
  ));
  const settle = async () => {
    await new Promise((resolve) => setTimeout(resolve, 200));
    flush();
  };
  view.getByRole("button", { name: "project" }).click();
  setCwd("/work/other");
  flush();
  answers[0](["docs"]);
  await settle();
  expect(screen.queryByRole("menu")).toBeNull();

  const other = view.getByRole("button", { name: "other" });
  fireEvent.keyDown(other, { key: "Enter" });
  fireEvent.keyDown(other, { key: "Escape" });
  answers[1](["docs"]);
  await settle();
  expect(screen.queryByRole("menu")).toBeNull();

  other.click();
  answers[2](["docs"]);
  await screen.findByRole("menu");
  setCwd("/work/third");
  flush();
  expect(screen.queryByRole("menu")).toBeNull();
  expect(document.activeElement).toBe(
    view.getByRole("button", { name: "third" }),
  );
});

it("puts the chat away from the same place without changing its size", () => {
  const [open, setOpen] = createSignal(false);
  const onAsk = vi.fn();
  const view = render(() => (
    <StatusBar
      cwd={null}
      home={null}
      onCd={vi.fn()}
      onAsk={onAsk}
      asking={open()}
      askStatus={open() ? { label: "Thinking" } : undefined}
      askShortcut="⌘I"
      privateActive={false}
    />
  ));
  const ask = view.getByRole("button", { name: "Ask Terax" });
  expect(ask.title).toBe("Ask Terax (⌘I)");
  setOpen(true);
  flush();
  expect(ask.getAttribute("aria-label")).toBe("Close Ask Terax");
  expect(ask.textContent).toBe("Ask Terax");
  ask.click();
  expect(onAsk).toHaveBeenCalledOnce();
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
