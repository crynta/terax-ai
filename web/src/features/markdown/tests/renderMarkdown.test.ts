import { expect, it } from "vitest";
import { parseMarkdown } from "../markdownContent";
import { renderMarkdown } from "../renderMarkdown";

function fenceLabel(source: string) {
  const { fragment } = renderMarkdown(parseMarkdown(source), {
    path: "/w/readme.md",
    boundary: "/w",
    signal: new AbortController().signal,
  });
  return fragment.querySelector("span.font-mono")?.textContent;
}

it("keeps fence languages that contain punctuation", () => {
  expect(fenceLabel("```js\nconst value = 1;\n```")).toBe("js");
  expect(fenceLabel("```c++\nint main() {}\n```")).toBe("c++");
  expect(fenceLabel("```c#\nclass A {}\n```")).toBe("c#");
  expect(fenceLabel("```objective-c\nid value;\n```")).toBe("objective-c");
});
