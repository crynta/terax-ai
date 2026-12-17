import { EditorSelection } from "@codemirror/state";
import { runScopeHandlers } from "@codemirror/view";
import { expect, it, vi } from "vitest";
import { createShellEditor } from "../../../block/lib/shellEditorCore";

it("keeps the complete draft and selection until the session accepts Enter", () => {
  const onSubmit = vi.fn().mockReturnValueOnce(false).mockReturnValueOnce(true);
  const editor = createShellEditor({
    parent: document.body,
    fontFamily: "monospace",
    fontSize: 14,
    fontWeight: "400",
    environment: { windows: () => false, paths: async () => null },
    onSubmit,
    onInterrupt: vi.fn(),
  });
  const { view } = editor;
  const enter = () =>
    runScopeHandlers(
      view,
      new KeyboardEvent("keydown", { key: "Enter" }),
      "editor",
    );
  try {
    const draft = "echo first\necho last";
    editor.setValue(draft);
    const selection = EditorSelection.create(
      [EditorSelection.range(4, 0), EditorSelection.cursor(draft.length)],
      1,
    );
    view.dispatch({ selection });
    expect(enter()).toBe(true);
    expect(editor.getValue()).toBe(draft);
    expect(view.state.selection.eq(selection)).toBe(true);
    expect(enter()).toBe(true);
    expect(editor.getValue()).toBe("");
    expect(onSubmit.mock.calls).toEqual([[draft], [draft]]);
  } finally {
    editor.destroy();
  }
});
