import { InlineRename } from "@/ui/InlineRename";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";

afterEach(cleanup);

it.each([{ isComposing: true }, { keyCode: 229 }])(
  "leaves Enter and Escape to the IME during composition (%o)",
  (composition) => {
    const onCommit = vi.fn();
    const onCancel = vi.fn();
    const view = render(() => (
      <InlineRename
        initial="Build"
        label="Rename"
        onCommit={onCommit}
        onCancel={onCancel}
      />
    ));
    const input = view.getByRole("textbox") as HTMLInputElement;
    for (const key of ["Enter", "Escape"]) {
      expect(fireEvent.keyDown(input, { key, ...composition })).toBe(true);
    }
    expect(onCommit).not.toHaveBeenCalled();
    expect(onCancel).not.toHaveBeenCalled();

    input.value = "Release";
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onCommit).toHaveBeenCalledExactlyOnceWith("Release");
  },
);
