import type { UpdaterStatus_Serialize } from "@/core/commands";
import { distroCommand, UpdaterNotice } from "@/features/updater/UpdaterNotice";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const commands = vi.hoisted(() => ({
  updaterDismiss: vi.fn().mockResolvedValue(null),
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
  screen.getByRole("button", { name: "Install & restart" }).click();
  flush();
  expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
  fireEvent.keyDown(dialog, { key: "Escape" });
  expect(commands.updaterDismiss).not.toHaveBeenCalled();

  const close = await screen.findByRole("button", { name: "Close" });
  close.click();
  expect(commands.updaterDismiss).toHaveBeenCalledOnce();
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

  screen.getByRole("button", { name: "Install & restart" }).click();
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
  expect(screen.getByText("50% — 4.0 KB")).toBeDefined();
  expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe(
    "50",
  );
  fireEvent.keyDown(dialog, { key: "Escape" });
  expect(commands.updaterDismiss).not.toHaveBeenCalled();
  setStatus({ kind: "ready" });
  flush();
  const installing = screen.getByRole("dialog", { name: "Installing update…" });
  expect(
    screen.getByText("Terax will restart automatically after installation."),
  ).toBeDefined();
  expect(
    screen.queryByRole("button", { name: "Install & restart" }),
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
