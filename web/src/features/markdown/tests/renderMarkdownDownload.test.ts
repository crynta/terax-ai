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
