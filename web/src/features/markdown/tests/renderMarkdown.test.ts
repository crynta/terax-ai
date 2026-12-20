import { expect, it, vi } from "vitest";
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

it("highlights an indented Objective-C directive in a fence", async () => {
  const { fragment } = renderMarkdown(
    parseMarkdown("```objective-c\n  @interface Example\n```"),
    {
      path: "/w/readme.md",
      boundary: "/w",
      signal: new AbortController().signal,
    },
  );
  const pre = fragment.querySelector("pre");
  await vi.waitFor(() => {
    expect(pre?.querySelector(".tok-keyword")?.textContent).toBe("@interface");
  });
});
