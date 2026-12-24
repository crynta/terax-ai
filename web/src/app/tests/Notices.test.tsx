import { cleanup, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import type { Notice_Serialize } from "@/core/commands";
import { toast, toastEntries } from "@/ui/toast";
import Notices from "../Notices";

const mocks = vi.hoisted(() => ({
  noticeDismiss: vi.fn().mockResolvedValue(null),
  reveal: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("@/core/commands", () => ({ commands: mocks }));
vi.mock("@tauri-apps/plugin-opener", () => ({
  revealItemInDir: mocks.reveal,
}));

const full: Notice_Serialize = {
  id: "unsaved",
  title: "Terax cannot save right now",
  text: "Free some space.",
  path: null,
};
const kept: Notice_Serialize = {
  id: "kept:tabs",
  title: "Could not open your tabs",
  text: "The file is kept.",
  path: "/data/terax-spaces.damaged.x.json",
};
const open = () => {
  flush();
  return toastEntries()
    .filter((entry) => !entry.closing)
    .map((entry) => entry.notification);
};

afterEach(() => {
  cleanup();
  toast.dismiss();
  flush();
  vi.clearAllMocks();
});

it("shows each until it is over, and does not count that as read", () => {
  const [items, setItems] = createSignal([full, kept]);
  render(() => <Notices items={items()} />);
  expect(open().map((n) => n.title)).toEqual([kept.title, full.title]);
  setItems([kept]);
  expect(open().map((n) => n.title)).toEqual([kept.title]);
  expect(mocks.noticeDismiss).not.toHaveBeenCalled();
});

it("keeps a closed one closed and shows the kept file", () => {
  render(() => <Notices items={[full, kept]} />);
  toast.dismiss("notice:unsaved");
  expect(mocks.noticeDismiss).toHaveBeenCalledExactlyOnceWith("unsaved");
  const [left] = open();
  left.action?.onClick?.(new MouseEvent("click"));
  expect(mocks.reveal).toHaveBeenCalledWith(kept.path);
  expect(mocks.noticeDismiss).toHaveBeenLastCalledWith("kept:tabs");
});
