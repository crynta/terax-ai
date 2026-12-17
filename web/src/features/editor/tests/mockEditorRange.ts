import { vi } from "vitest";

export function mockEditorRange() {
  // jsdom omits the Range geometry used by CodeMirror's cursor layer.
  const createRange = document.createRange.bind(document);
  vi.spyOn(document, "createRange").mockImplementation(() =>
    Object.assign(createRange(), {
      getClientRects: () => [],
      getBoundingClientRect: () => new DOMRect(),
    }),
  );
}
