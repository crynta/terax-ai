import type { UpdaterStatus_Serialize } from "@/core/commands";
import { UpdaterNotice } from "@/features/updater/UpdaterNotice";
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
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function () {
    this.open = false;
  };
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("only installs on confirmation and follows native download and restart states", () => {
  render(() => <UpdaterNotice />);
  expect(screen.queryByRole("dialog")).toBeNull();
  setStatus({
    kind: "available",
    update: { version: "0.10.1", body: "Release notes" },
  });
  flush();
  expect(
    screen.getByRole("dialog", { name: "Terax v0.10.1 is available" }),
  ).toBeDefined();
  expect(screen.getByText("Release notes")).toBeDefined();
  expect(commands.updaterDownloadAndInstall).not.toHaveBeenCalled();

  screen.getByRole("button", { name: "Install & restart" }).click();
  expect(commands.updaterDownloadAndInstall).toHaveBeenCalledOnce();
  setStatus({ kind: "downloading", downloaded: 4096, contentLength: null });
  flush();
  expect(
    screen.getByRole("progressbar").getAttribute("aria-valuenow"),
  ).toBeNull();
  setStatus({ kind: "downloading", downloaded: 4096, contentLength: 8192 });
  flush();
  const dialog = screen.getByRole("dialog", { name: "Downloading update…" });
  expect(screen.getByText("50% — 4.0 KB")).toBeDefined();
  expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe(
    "50",
  );
  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  expect(commands.updaterDismiss).not.toHaveBeenCalled();
  setStatus({ kind: "ready" });
  flush();
  expect(screen.getByRole("dialog", { name: "Update ready" })).toBeDefined();
  expect(screen.getByText("Restart Terax to finish installing.")).toBeDefined();
  expect(
    screen.queryByRole("button", { name: "Install & restart" }),
  ).toBeNull();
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
  expect(screen.getByText("$ yay -S terax-bin")).toBeDefined();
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
