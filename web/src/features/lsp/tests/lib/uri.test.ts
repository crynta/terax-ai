import { describe, expect, it } from "vitest";
import { fileUriToPath, pathToFileUri } from "../../lib/uri";

describe("pathToFileUri", () => {
  it("encodes a unix path", () => {
    expect(pathToFileUri("/Users/me/src/app.ts")).toBe(
      "file:///Users/me/src/app.ts",
    );
  });

  it("encodes a windows path with drive letter", () => {
    expect(pathToFileUri("C:/Users/me/app.ts")).toBe(
      "file:///C:/Users/me/app.ts",
    );
    expect(pathToFileUri("C:\\Users\\me\\app.ts")).toBe(
      "file:///C:/Users/me/app.ts",
    );
    expect(pathToFileUri("c:/Users/me/app.ts")).toBe(
      "file:///c:/Users/me/app.ts",
    );
  });

  it("percent-encodes special characters but not colon or plus", () => {
    expect(pathToFileUri("/a b/c#d/e%f/g+h.ts")).toBe(
      "file:///a%20b/c%23d/e%25f/g+h.ts",
    );
  });
});

describe("fileUriToPath", () => {
  it("roundtrips unix paths", () => {
    expect(fileUriToPath(pathToFileUri("/Users/me/a b/app.ts"))).toBe(
      "/Users/me/a b/app.ts",
    );
    expect(fileUriToPath(pathToFileUri("/tmp/a\\b.ts"))).toBe("/tmp/a\\b.ts");
  });

  it("strips the leading slash on windows drive URIs", () => {
    expect(fileUriToPath("file:///C:/Users/me/app.ts")).toBe(
      "C:/Users/me/app.ts",
    );
  });

  it("rejects non-file uris", () => {
    expect(fileUriToPath("https://example.com/x")).toBeNull();
  });

  it("recognizes encoded Windows drives without folding filename case", () => {
    expect(fileUriToPath("file:///d%3A/repo/A%20%23%25.ts")).toBe(
      "D:/repo/A #%.ts",
    );
    expect(fileUriToPath("file:///D:/repo/a.ts")).toBe("D:/repo/a.ts");
    expect(fileUriToPath("file:///home/dev/d%3A/a.ts")).toBe(
      "/home/dev/d:/a.ts",
    );
  });

  it("uses only the local file path for a definition", () => {
    expect(fileUriToPath("file://localhost/d%3A/src/a%23b.ts#L4")).toBe(
      "D:/src/a#b.ts",
    );
    expect(fileUriToPath("file://LOCALHOST/tmp/a%3Fb.ts?rev=2")).toBe(
      "/tmp/a?b.ts",
    );
    expect(fileUriToPath("file:/tmp/c%2B%2B.ts")).toBe("/tmp/c++.ts");
  });

  it("never treats a remote authority or a relative URI as a local path", () => {
    expect(fileUriToPath("file://build-host/repo/app.ts")).toBeNull();
    expect(fileUriToPath("file:app.ts")).toBeNull();
  });

  it("ignores invalid percent escapes in locations", () => {
    expect(fileUriToPath("file:///d%3a/src/bad%2.ts")).toBeNull();
  });
});
