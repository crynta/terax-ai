import { describe, expect, it } from "vitest";
import { checkReadable } from "@/core/pathReadPolicy";
import {
  isAllowedLocalImage,
  isInsideRoot,
  previewBoundary,
  resolveRelativeAsset,
} from "../../lib/assetPath";

describe("resolveRelativeAsset", () => {
  const base = "/work/proj/docs/guide.md";

  it("resolves sibling and nested references", () => {
    expect(resolveRelativeAsset(base, "a.png")).toBe("/work/proj/docs/a.png");
    expect(resolveRelativeAsset(base, "./img/a.png")).toBe(
      "/work/proj/docs/img/a.png",
    );
  });

  it("walks up with .. but never above the root", () => {
    expect(resolveRelativeAsset(base, "../assets/a.png")).toBe(
      "/work/proj/assets/a.png",
    );
    expect(resolveRelativeAsset(base, "../../../../../a.png")).toBe("/a.png");
  });

  it("decodes percent escapes and drops query and fragment", () => {
    expect(resolveRelativeAsset(base, "my%20pic.png?raw=1#x")).toBe(
      "/work/proj/docs/my pic.png",
    );
    expect(resolveRelativeAsset(base, "bad%E0%A4%A.png")).toBe(
      "/work/proj/docs/bad%E0%A4%A.png",
    );
  });

  it("leaves non-relative references alone", () => {
    for (const src of [
      "",
      "#top",
      "/abs/a.png",
      "//cdn.example.com/a.png",
      "https://example.com/a.png",
      "data:image/png;base64,AAAA",
      "asset://localhost/x",
      "C:\\img\\a.png",
    ]) {
      expect(resolveRelativeAsset(base, src)).toBeNull();
    }
  });

  it("keeps Windows separators and drive roots", () => {
    expect(
      resolveRelativeAsset("C:\\proj\\docs\\guide.md", "../img/a.png"),
    ).toBe("C:\\proj\\img\\a.png");
  });
});

const policy = (boundary: string) => ({
  boundary,
  isReadable: (abs: string) => checkReadable(abs).ok,
});

describe("isInsideRoot / previewBoundary", () => {
  it("is lexical and separator-agnostic, never matching siblings", () => {
    expect(isInsideRoot("/w/p", "/w/p/a/b.png")).toBe(true);
    expect(isInsideRoot("/w/p/", "/w/p/a.png")).toBe(true);
    expect(isInsideRoot("/w/p", "/w/p")).toBe(false);
    expect(isInsideRoot("/w/p", "/w/prod/a.png")).toBe(false);
    expect(isInsideRoot("C:\\W\\P", "c:/w/p/a.png")).toBe(true);
  });

  it("uses the workspace root when it holds the document, else the document folder", () => {
    expect(previewBoundary("/w/p/docs/a.md", "/w/p")).toBe("/w/p");
    expect(previewBoundary("/other/docs/a.md", "/w/p")).toBe("/other/docs");
    expect(previewBoundary("/w/p/docs/a.md", null)).toBe("/w/p/docs");
  });
});

describe("isAllowedLocalImage", () => {
  const p = policy("/w/p");

  it("allows image types inside the boundary", () => {
    for (const ext of [
      "png",
      "JPG",
      "jpeg",
      "gif",
      "webp",
      "avif",
      "svg",
      "bmp",
      "ico",
    ]) {
      expect(isAllowedLocalImage(`/w/p/img/a.${ext}`, p)).toBe(true);
    }
  });

  it("refuses paths outside the boundary", () => {
    expect(isAllowedLocalImage("/w/other/a.png", p)).toBe(false);
    expect(isAllowedLocalImage("/home/me/a.png", p)).toBe(false);
    expect(isAllowedLocalImage("/w/prod/a.png", p)).toBe(false);
  });

  it("refuses anything that is not an image type", () => {
    for (const name of [
      "notes.md",
      "id_rsa",
      "a.png.txt",
      "a",
      ".png",
      "data.json",
      "x.html",
    ]) {
      expect(isAllowedLocalImage(`/w/p/${name}`, p)).toBe(false);
    }
  });

  it("refuses secret paths even when they look like images", () => {
    expect(isAllowedLocalImage("/w/p/.ssh/shot.png", p)).toBe(false);
    expect(isAllowedLocalImage("/w/p/.git/logo.png", p)).toBe(false);
    expect(isAllowedLocalImage("/w/p/.env.png", p)).toBe(false);
    expect(isAllowedLocalImage("/w/p/key.pem.png", p)).toBe(false);
  });
});
