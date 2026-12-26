import type { UpdaterStatus_Serialize } from "@/core/commands";
import {
  distroCommand,
  plainNotes,
  UpdaterNotice,
} from "@/features/updater/UpdaterNotice";
import { toast, toastEntries } from "@/ui/toast";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const commands = vi.hoisted(() => ({
  updaterDismiss: vi.fn().mockResolvedValue(null),
  updaterRestartNow: vi.fn().mockResolvedValue(null),
  updaterDownloadAndInstall: vi.fn().mockResolvedValue(null),
}));
const opener = vi.hoisted(() => ({ openUrl: vi.fn().mockResolvedValue(null) }));
vi.mock("@/core/commands", () => ({ commands }));
vi.mock("@tauri-apps/plugin-opener", () => opener);
vi.mock("@/core/state", () => ({ useTopic: () => topic }));

const [status, setStatus] = createSignal<UpdaterStatus_Serialize>({
  kind: "idle",
});
const topic = {
  get value() {
    return { status: status(), lastCheck: null };
  },
};

beforeEach(() => {
  vi.clearAllMocks();
  setStatus({ kind: "idle" });
  flush();
  vi.stubGlobal("navigator", {
    clipboard: { writeText: vi.fn().mockResolvedValue(undefined) },
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("allows dismissal again if the install request leaves the offer open", async () => {
  setStatus({ kind: "available", update: { version: "0.10.1", body: null } });
  flush();
  render(() => <UpdaterNotice />);
  const dialog = await screen.findByRole("dialog");
  expect(screen.getByRole("button", { name: "Close" })).toBeDefined();
  screen.getByRole("button", { name: "Install and restart" }).click();
  flush();
  expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
  fireEvent.keyDown(dialog, { key: "Escape" });
  expect(commands.updaterDismiss).not.toHaveBeenCalled();

  const close = await screen.findByRole("button", { name: "Close" });
  close.click();
  expect(commands.updaterDismiss).toHaveBeenCalledOnce();
});

it("keeps the lines of the release notes and drops their marks", () => {
  expect(
    plainNotes(
      "## New\r\n\r\n- **Fast** search, see [notes](https://a.b)\n- `rg`\n",
    ),
  ).toBe("New\n\n• Fast search, see notes\n• rg");
});

it("says why an update could not be installed", () => {
  const notify = vi.spyOn(toast, "error").mockImplementation(() => "");
  render(() => <UpdaterNotice />);
  setStatus({ kind: "error", message: "offline" });
  flush();
  expect(notify).not.toHaveBeenCalled();
  setStatus({ kind: "downloading", downloaded: 1, contentLength: null });
  flush();
  setStatus({ kind: "error", message: "invalid signature" });
  flush();
  expect(notify).toHaveBeenCalledExactlyOnceWith(
    "Could not install the update",
    { description: "invalid signature" },
  );
});

it("only installs on confirmation and follows native download and restart states", async () => {
  render(() => <UpdaterNotice />);
  expect(screen.queryByRole("dialog")).toBeNull();
  setStatus({
    kind: "available",
    update: { version: "0.10.1", body: "Release notes" },
  });
  flush();
  await vi.dynamicImportSettled();
  flush();
  expect(
    await screen.findByRole("dialog", { name: "Terax v0.10.1 is available" }),
  ).toBeDefined();
  expect(screen.getByText("Release notes")).toBeDefined();
  expect(commands.updaterDownloadAndInstall).not.toHaveBeenCalled();

  screen.getByRole("button", { name: "Install and restart" }).click();
  expect(commands.updaterDownloadAndInstall).toHaveBeenCalledOnce();
  setStatus({ kind: "downloading", downloaded: 4096, contentLength: null });
  flush();
  expect(
    (await screen.findByRole("progressbar")).getAttribute("aria-valuenow"),
  ).toBeNull();
  setStatus({ kind: "downloading", downloaded: 4096, contentLength: 8192 });
  flush();
  const dialog = screen.getByRole("dialog", { name: "Downloading update…" });
  expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
  expect(screen.getByText("4.0 KB of 8.0 KB")).toBeDefined();
  expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe(
    "50",
  );
  fireEvent.keyDown(dialog, { key: "Escape" });
  expect(commands.updaterDismiss).not.toHaveBeenCalled();
  setStatus({ kind: "ready" });
  flush();
  const installing = screen.getByRole("dialog", { name: "Installing update…" });
  expect(
    screen.getByText("Terax restarts by itself when this is done."),
  ).toBeDefined();
  expect(
    screen.queryByRole("button", { name: "Install and restart" }),
  ).toBeNull();
  expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
  fireEvent.keyDown(installing, { key: "Escape" });
  expect(commands.updaterDismiss).not.toHaveBeenCalled();
});

it("changes Linux distribution instructions and opens the release only on click", async () => {
  const releaseUrl = "https://github.com/crynta/terax-ai/releases/tag/v0.10.1";
  setStatus({
    kind: "manual-available",
    info: {
      version: "0.10.1",
      currentVersion: "0.10.0",
      body: "",
      releaseUrl,
    },
  });
  flush();
  render(() => <UpdaterNotice />);
  expect(await screen.findByText("$ yay -S terax-bin")).toBeDefined();
  expect(screen.getByRole("button", { name: "Close" })).toBeDefined();
  screen.getByRole("button", { name: "Debian / Ubuntu" }).click();
  flush();
  expect(
    screen.getByText("$ sudo apt install ./Terax_0.10.1_amd64.deb"),
  ).toBeDefined();
  screen.getByRole("button", { name: "Copy" }).click();
  await screen.findByRole("button", { name: "Copied" });
  expect(navigator.clipboard.writeText).toHaveBeenCalledWith(
    "sudo apt install ./Terax_0.10.1_amd64.deb",
  );
  expect(opener.openUrl).not.toHaveBeenCalled();
  screen.getByRole("button", { name: "Download package" }).click();
  expect(opener.openUrl).toHaveBeenCalledWith(releaseUrl);
  screen.getByRole("button", { name: "Later" }).click();
  expect(commands.updaterDismiss).toHaveBeenCalledOnce();
  expect(commands.updaterDownloadAndInstall).not.toHaveBeenCalled();
  setStatus({ kind: "idle" });
  flush();
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("names the Linux package built for the running architecture", () => {
  expect(distroCommand("debian", "0.10.1", "x86_64")).toBe(
    "sudo apt install ./Terax_0.10.1_amd64.deb",
  );
  expect(distroCommand("debian", "0.10.1", "aarch64")).toBe(
    "sudo apt install ./Terax_0.10.1_arm64.deb",
  );
  expect(distroCommand("fedora", "0.10.1", "x86_64")).toBe(
    "sudo dnf install ./Terax-0.10.1-1.x86_64.rpm",
  );
  expect(distroCommand("fedora", "0.10.1", "aarch64")).toBe(
    "sudo dnf install ./Terax-0.10.1-1.aarch64.rpm",
  );
  expect(distroCommand("arch", "0.10.1", "aarch64")).toBe("yay -S terax-bin");
});

it("waits for work without covering the window, and can restart or wait for later", () => {
  const shown = () => {
    flush();
    return toastEntries().find(({ closing }) => !closing)?.notification;
  };
  const losses = [
    {
      kind: "waiting" as const,
      name: "Fix the login",
      agent: "codex",
      folder: "app",
      leafId: 1,
      tabId: null,
    },
  ];
  render(() => <UpdaterNotice />);
  setStatus({ kind: "waiting", losses });
  flush();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(shown()?.description).toBe(
    "Terax restarts when this is done: Codex waits for your decision on “Fix the login”.",
  );
  shown()?.action?.onClick?.(new MouseEvent("click"));
  expect(commands.updaterRestartNow).toHaveBeenCalledOnce();
  setStatus({ kind: "ready" });
  flush();
  expect(commands.updaterDismiss).not.toHaveBeenCalled();

  setStatus({ kind: "waiting", losses: [] });
  expect(shown()?.description).toContain("restarts in a few seconds");
  toast.dismiss("update-waiting");
  expect(commands.updaterDismiss).toHaveBeenCalledOnce();
});
