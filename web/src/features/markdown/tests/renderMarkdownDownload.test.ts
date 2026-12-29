import { expect, it, vi } from "vitest";
import { parseMarkdown } from "../markdownContent";
import { downloadImage } from "../markdownDownloads";
import { renderMarkdown } from "../renderMarkdown";

vi.mock("../markdownDownloads", () => ({ downloadImage: vi.fn() }));

it("downloads a linked image without opening the link", () => {
  const openFile = vi.fn();
  const { fragment } = renderMarkdown(
    parseMarkdown("[![chart](./chart.png)](./details.md)"),
    {
      path: "/w/readme.md",
      boundary: "/w",
      openFile,
      signal: new AbortController().signal,
    },
  );
  document.body.append(fragment);
  const image = document.querySelector("img");
  const download = document.querySelector("button");
  if (!image || !download) throw new Error("Missing image or download button");
  image.dispatchEvent(new Event("load"));
  expect(download.hidden).toBe(false);

  download.dispatchEvent(
    new MouseEvent("click", { bubbles: true, cancelable: true }),
  );
  expect(downloadImage).toHaveBeenCalledOnce();
  expect(openFile).not.toHaveBeenCalled();

  image.dispatchEvent(
    new MouseEvent("click", { bubbles: true, cancelable: true }),
  );
  expect(openFile).toHaveBeenCalledExactlyOnceWith(
    "/w/details.md",
    true,
    undefined,
  );
});

it("keeps a middle click on Download out of the external link", () => {
  const { fragment } = renderMarkdown(
    parseMarkdown("[![chart](./chart.png)](https://example.com)"),
    {
      path: "/w/readme.md",
      boundary: "/w",
      signal: new AbortController().signal,
    },
  );
  const anchor = fragment.querySelector("a");
  const download = fragment.querySelector("button");
  if (!anchor || !download) throw new Error("Missing linked download");
  const activate = vi.fn();
  anchor.addEventListener("auxclick", activate);
  const event = new MouseEvent("auxclick", {
    bubbles: true,
    cancelable: true,
    button: 1,
  });
  download.dispatchEvent(event);
  expect(event.defaultPrevented).toBe(true);
  expect(activate).not.toHaveBeenCalled();
});
