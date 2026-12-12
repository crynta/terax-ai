import { EditorState, Prec } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { afterEach, expect, test, vi } from "vitest";
import {
  createInlineCompletion,
  type InlineCompletionProvider,
} from "../inlineCompletion";

let view: EditorView | undefined;

afterEach(() => {
  view?.destroy();
  view = undefined;
  vi.useRealTimers();
});

function editor(
  request: InlineCompletionProvider,
  trigger: "auto" | "manual" = "manual",
  popup?: () => boolean,
) {
  const integration = createInlineCompletion({
    request,
    trigger: () => trigger,
    path: () => "/test/sample.ts",
    language: () => "ts",
  });
  view = new EditorView({
    state: EditorState.create({
      doc: "const ke",
      selection: { anchor: 8 },
      extensions: [
        ...(popup
          ? [Prec.highest(keymap.of([{ key: "Tab", run: popup }]))]
          : []),
        integration.extension,
      ],
    }),
  });
  const mounted = view;
  return {
    view: mounted,
    trigger: () => integration.trigger(mounted),
    ghost: () => mounted.dom.querySelector(".cm-ai-ghost"),
    key: (key: string) =>
      mounted.contentDOM.dispatchEvent(
        new KeyboardEvent("keydown", { key, bubbles: true }),
      ),
  };
}

test("renders trimmed ghost text and lets an active popup handle Tab first", async () => {
  const request = vi.fn(async () => "key = 1");
  const popup = vi.fn(() => true);
  const completion = editor(request, "manual", popup);
  expect(completion.trigger()).toBe(true);
  expect(request).toHaveBeenCalledExactlyOnceWith(
    {
      prefix: "const ke",
      suffix: "",
      filename: "/test/sample.ts",
      language: "ts",
      indentUnit: "  ",
    },
    expect.any(AbortSignal),
  );
  await vi.waitFor(() => expect(completion.ghost()?.textContent).toBe("y = 1"));

  completion.key("Tab");
  expect(popup).toHaveBeenCalledOnce();
  expect(completion.view.state.doc.toString()).toBe("const ke");
  expect(completion.ghost()?.textContent).toBe("y = 1");
  popup.mockReturnValue(false);
  completion.key("Tab");
  expect(completion.view.state.doc.toString()).toBe("const key = 1");
  expect(completion.ghost()).toBeNull();
});

test("ignores a response after moving away and back to the original caret", async () => {
  let resolve!: (text: string) => void;
  const result = new Promise<string>((settle) => {
    resolve = settle;
  });
  const request = vi.fn<InlineCompletionProvider>(() => result);
  const completion = editor(request);
  completion.trigger();
  completion.view.dispatch({ selection: { anchor: 0 } });
  completion.view.dispatch({ selection: { anchor: 8 } });
  expect(request.mock.calls[0][1].aborted).toBe(true);
  resolve("key = 1");
  await result;
  expect(completion.ghost()).toBeNull();
});

test("debounces auto completion and cancels it when Escape dismisses the preview", async () => {
  vi.useFakeTimers();
  const request = vi.fn(async () => "index = 1;\nnext();");
  const completion = editor(request, "auto");
  completion.view.dispatch({
    changes: { from: 8, insert: "i" },
    selection: { anchor: 9 },
    userEvent: "input.type",
  });
  await vi.advanceTimersByTimeAsync(349);
  expect(request).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(request).toHaveBeenCalledOnce();
  expect(
    completion.view.dom.querySelector(".cm-ai-ghost-block")?.textContent,
  ).toBe("next();");
  completion.key("Escape");
  expect(completion.ghost()).toBeNull();
  expect(completion.view.state.doc.toString()).toBe("const kei");
});
