import { commands } from "@/core/commands";
import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { composerTrigger, createComposerPicker } from "../composerPicker";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("searches from the caret and leaves embedded # and @ characters alone", () => {
  expect(composerTrigger("inspect @src next", 12)).toEqual({
    start: 8,
    end: 12,
    kind: "@",
    query: "src",
  });
  expect(composerTrigger("owner@domain", 12)).toBeUndefined();
  expect(composerTrigger("issue#10", 8)).toBeUndefined();
});

it("keeps stale file results out of the active snippet picker", async () => {
  const search = vi.spyOn(commands, "fsSearch");
  let finish!: (v: Awaited<ReturnType<typeof commands.fsSearch>>) => void;
  search.mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  vi.spyOn(commands, "aiSnippetsLoad").mockResolvedValue([
    { handle: "docs", name: "Update docs" },
  ]);
  let picker!: ReturnType<typeof createComposerPicker>;
  render(() => {
    picker = createComposerPicker(
      () => "/workspace",
      () => ({ kind: "local" }),
    );
    return null;
  });
  picker.setTrigger(composerTrigger("@src", 4));
  flush();
  await waitFor(() => expect(search).toHaveBeenCalledOnce());
  picker.setTrigger(composerTrigger("#doc", 4));
  flush();
  await waitFor(() => expect(picker.choices()[0]?.token).toBe("#docs"));
  finish({ hits: [], cancelled: false, truncated: false });
  await Promise.resolve();
  flush();
  expect(picker.choices()[0]?.token).toBe("#docs");
});
