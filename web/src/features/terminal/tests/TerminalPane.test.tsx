import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { TerminalPane } from "../TerminalPane";

const mocks = vi.hoisted(() => {
  const session = {
    backend: "ghostty-webgpu",
    retry: vi.fn(),
    error: vi.fn(),
    model: () => null,
    screenReader: () => false,
    focus: vi.fn(),
    write: vi.fn(),
    writeAtPrompt: vi.fn(),
    getBuffer: vi.fn(),
    getBufferAsync: vi.fn(),
    getSelection: vi.fn(),
  };
  return {
    session,
    bind: vi.fn().mockReturnValue(session),
    blocks: {
      getMode: () => "prompt",
      focus: vi.fn(),
      model: {
        rows: 20,
        bufferLineAtViewportRow: (row: number) => row + 100,
        trackedSelection: vi.fn(),
      },
      controller: { selectAtLine: vi.fn() },
    },
  };
});

vi.mock("../createTerminalSession", () => ({
  createTerminalSession: mocks.bind,
}));
vi.mock("../TerminalBlockOverlay", () => ({
  default: () => null,
}));
vi.mock("@shared/modules/terminal/ghostty/ghosttySession", () => ({
  ghosttyBlockGeometry: () => ({ top: 10, height: 20 }),
}));
vi.mock("@shared/modules/terminal/ghostty/ghosttyBlockSessions", () => ({
  ghosttyBlocks: () => mocks.blocks,
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

it("keeps the same surface and handle through visibility changes and retries renderer errors", () => {
  const [visible, setVisible] = createSignal(true);
  const registerHandle = vi.fn();
  mocks.session.error.mockReturnValue({
    kind: "renderer",
    message: "GPU unavailable",
  });
  const view = render(() => (
    <TerminalPane
      tabId={11}
      leafId={17}
      visible={visible()}
      focused={visible()}
      dropTarget
      registerHandle={registerHandle}
    />
  ));
  flush();
  const sessionOptions = mocks.bind.mock.calls[0][0];
  const surface = sessionOptions.container();
  const pane = surface.parentElement;
  expect(sessionOptions.tabId).toBe(11);
  expect(registerHandle).toHaveBeenCalledWith(17, mocks.session);
  expect(pane.dataset.terminalDropLeaf).toBe("17");
  expect(screen.getByText("Drop file path here")).toBeDefined();
  expect(screen.getByRole("alert").textContent).toContain("GPU unavailable");
  fireEvent.click(screen.getByRole("button", { name: "Retry display" }));
  expect(mocks.session.retry).toHaveBeenCalledOnce();

  setVisible(false);
  flush();
  expect(sessionOptions.visible()).toBe(false);
  expect(sessionOptions.focused()).toBe(false);
  expect(sessionOptions.container()).toBe(surface);
  expect(pane.dataset.terminalDropLeaf).toBeUndefined();
  expect(screen.queryByText("Drop file path here")).toBeNull();
  view.unmount();
  expect(registerHandle).toHaveBeenLastCalledWith(17, null);
});

it("selects command blocks on plain clicks while leaving selection and modifier gestures alone", () => {
  mocks.session.error.mockReturnValue(null);
  render(() => <TerminalPane tabId={11} leafId={17} visible blocks />);
  flush();
  const surface = mocks.bind.mock.calls[0][0].container();
  const press = (options?: PointerEventInit) =>
    fireEvent.pointerDown(surface, {
      button: 0,
      clientY: 55,
      pointerId: 1,
      bubbles: true,
      ...options,
    });
  const release = (clientY: number) =>
    fireEvent.pointerUp(surface, {
      clientY,
      pointerId: 1,
      bubbles: true,
    });

  press();
  release(55);
  expect(mocks.blocks.controller.selectAtLine).toHaveBeenCalledWith(102);
  press({ metaKey: true });
  release(55);
  press();
  release(65);
  press();
  fireEvent.mouseDown(surface, { detail: 2 });
  release(55);
  mocks.blocks.model.trackedSelection.mockReturnValueOnce({});
  press();
  release(55);
  expect(mocks.blocks.controller.selectAtLine).toHaveBeenCalledOnce();
  expect(mocks.blocks.focus).toHaveBeenCalled();
});
