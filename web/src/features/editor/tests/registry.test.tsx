import { editorRegistry } from "@/features/editor/registry";
import type { FilePane } from "@/features/editor/FilePane";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import type { ComponentProps } from "solid-js";
import { afterEach, assert, expect, it, vi } from "vitest";

const { request, controller } = vi.hoisted(() => ({
  request: {
    filename: "/work/file.ts",
    prefix: "const ",
    suffix: "",
    language: "typescript",
    indentUnit: "  ",
  },
  controller: new AbortController(),
}));

vi.mock("@/features/editor/FilePane", () => ({
  FilePane(props: ComponentProps<typeof FilePane>) {
    return (
      <button
        type="button"
        onClick={() => void props.completeInline?.(request, controller.signal)}
      >
        Complete
      </button>
    );
  },
}));

afterEach(cleanup);

it("passes the editor's owning workspace and cancellation signal to native completion", async () => {
  const env = { kind: "wsl", distro: "Debian" } as const;
  const nativeCompletion = vi.fn(async () => "name");
  const spaceFor = vi.fn((_id: number) => ({
    id: "space-a",
    name: "Work",
    root: "/work",
    createdAt: null,
    updatedAt: null,
    env,
  }));
  const Editor = editorRegistry({
    spaceFor,
    open: vi.fn(),
    close: vi.fn(),
    nativeCompletion,
  }).editor;
  assert.isDefined(Editor);
  const view = render(() => (
    <Editor
      kind="editor"
      tab={{
        kind: "editor",
        id: 8,
        path: request.filename,
        title: "file.ts",
        preview: false,
        cold: false,
        dirty: false,
        overrideLanguage: null,
      }}
      visible
      registerCapabilities={() => () => {}}
    />
  ));
  fireEvent.click(await view.findByRole("button", { name: "Complete" }));
  expect(spaceFor).toHaveBeenCalledWith(8);
  expect(nativeCompletion).toHaveBeenCalledExactlyOnceWith(
    request,
    controller.signal,
    env,
  );
});
