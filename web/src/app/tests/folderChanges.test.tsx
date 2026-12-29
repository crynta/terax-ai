import { folderChanges } from "@/app/folderChanges";
import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({ scmOpen: vi.fn() }));
vi.mock("@/core/commands", () => ({ commands: native }));
vi.mock("@/core/state", () => ({
  useStateStreamToken: () => () => "session",
  useTopic: (name: string) => ({ value: { branch: name } }),
}));
afterEach(cleanup);

it("follows the folder on screen and forgets it where there is no Git", async () => {
  const late: ((topic: unknown) => void)[] = [];
  native.scmOpen.mockImplementation((path: string) =>
    path === "/slow"
      ? new Promise((resolve) => late.push(resolve))
      : Promise.resolve(path === "/plain" ? null : { summaryTopic: path }),
  );
  const [folder, setFolder] = createSignal("/a");
  let here!: ReturnType<typeof folderChanges>;
  render(() => {
    here = folderChanges({
      native: true,
      folder,
      env: () => ({ kind: "local" }),
    });
    return <div>{here()?.branch}</div>;
  });
  await waitFor(() => expect(here()?.branch).toBe("/a"));
  setFolder("/slow");
  flush();
  expect(here()?.branch).toBe("/a");
  setFolder("/b");
  await waitFor(() => expect(here()?.branch).toBe("/b"));
  late[0]({ summaryTopic: "/slow" });
  await Promise.resolve();
  flush();
  expect(here()?.branch).toBe("/b");
  setFolder("/plain");
  await waitFor(() => expect(here()).toBeUndefined());
});
