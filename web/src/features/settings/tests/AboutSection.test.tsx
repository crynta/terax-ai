import { commands, type UpdaterStatus_Serialize } from "@/core/commands";
import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { AboutGroups } from "../AboutSection";
import { SettingsProvider } from "../form";

const state = vi.hoisted(() => ({
  status: (): UpdaterStatus_Serialize => ({ kind: "idle" }),
  openUrl: vi.fn(async () => {}),
  platform: vi.fn(() => "macos"),
}));
vi.mock("@/core/state", () => ({
  useTopic: (name: string) => ({
    get value() {
      return name === "settings" ? {} : { status: state.status() };
    },
  }),
}));
vi.mock("@/core/commands", () => ({
  commands: {
    updaterCheckNow: vi.fn(async () => null),
    updaterDownloadAndInstall: vi.fn(async () => null),
  },
}));
vi.mock("@tauri-apps/api/app", () => ({
  getVersion: async () => "0.9.0",
  getName: async () => "Terax",
}));
vi.mock("@tauri-apps/plugin-os", () => ({
  platform: state.platform,
  arch: () => "aarch64",
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: state.openUrl }));
afterEach(cleanup);
it("shows native metadata and follows each update status from the topic", async () => {
  const [status, setStatus] = createSignal<UpdaterStatus_Serialize>({
    kind: "idle",
  });
  state.status = status;
  const view = render(() => (
    <SettingsProvider>
      <AboutGroups />
    </SettingsProvider>
  ));
  expect(await view.findByText(/^macOS · aarch64 · v0\.9\.0/)).toBeTruthy();
  fireEvent.click(view.getByRole("button", { name: "Check for updates" }));
  expect(commands.updaterCheckNow).toHaveBeenCalledOnce();
  setStatus({ kind: "available", update: { version: "1.0", body: null } });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Install v1.0" }));
  expect(commands.updaterDownloadAndInstall).toHaveBeenCalledOnce();
  setStatus({ kind: "downloading", downloaded: 37, contentLength: 100 });
  flush();
  expect(view.getByText("Downloading the new version 37%")).toBeTruthy();
  setStatus({ kind: "error", message: "Transport unavailable" });
  flush();
  expect(
    view.getByText("Could not check for updates. Transport unavailable"),
  ).toBeTruthy();
  setStatus({
    kind: "manual-available",
    info: {
      currentVersion: "0.9",
      version: "1.0",
      releaseUrl: "https://terax.app/release",
      body: "",
    },
  });
  flush();
  fireEvent.click(view.getByRole("button", { name: "Update to v1.0" }));
  expect(state.openUrl).toHaveBeenCalledWith("https://terax.app/release");
});

it("keeps the version and leaves the platform line empty when the OS plugin fails", async () => {
  state.platform.mockImplementationOnce(() => {
    throw new Error("Platform unavailable");
  });
  const view = render(() => (
    <SettingsProvider>
      <AboutGroups />
    </SettingsProvider>
  ));
  await waitFor(() => expect(view.getByText(/^v0\.9\.0 ·/)).toBeTruthy());
  expect(view.queryByText(/macOS/)).toBeNull();
  expect(view.queryByRole("alert")).toBeNull();
});
