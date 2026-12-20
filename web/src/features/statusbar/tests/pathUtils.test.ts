import { segmentsFromCwd } from "@/features/statusbar/pathUtils";
import { describe, expect, it } from "vitest";

function shape(cwd: string, home: string | null) {
  return segmentsFromCwd(cwd, home).map((s) => ({
    label: s.label,
    fullPath: s.fullPath,
    isHome: s.isHome,
  }));
}

describe("segmentsFromCwd", () => {
  it("renders a path under home with a ~ root and accumulated paths", () => {
    expect(shape("/Users/me/projects/terax", "/Users/me")).toEqual([
      { label: "~", fullPath: "/Users/me", isHome: true },
      { label: "projects", fullPath: "/Users/me/projects", isHome: false },
      { label: "terax", fullPath: "/Users/me/projects/terax", isHome: false },
    ]);
  });

  it("collapses the home directory itself to a single ~ segment", () => {
    expect(shape("/Users/me", "/Users/me")).toEqual([
      { label: "~", fullPath: "/Users/me", isHome: true },
    ]);
  });

  it("does not treat a sibling that merely shares the home prefix as home", () => {
    const segments = shape("/Users/mefoo", "/Users/me");
    expect(segments[0]).toEqual({ label: "/", fullPath: "/", isHome: false });
    expect(segments.map((s) => s.label)).toEqual(["/", "Users", "mefoo"]);
  });

  it("preserves the cwd spelling for Windows and UNC home actions", () => {
    expect(shape("c:\\users\\ME\\repo", "C:/Users/me")).toEqual([
      { label: "~", fullPath: "c:/users/ME", isHome: true },
      { label: "repo", fullPath: "c:/users/ME/repo", isHome: false },
    ]);
    expect(shape("//Server/Share/ME/repo", "//server/share/ME")).toEqual([
      { label: "~", fullPath: "//Server/Share/ME", isHome: true },
      { label: "repo", fullPath: "//Server/Share/ME/repo", isHome: false },
    ]);
    expect(shape("/Home/Me/repo", "/home/me").map((s) => s.label)).toEqual([
      "/",
      "Home",
      "Me",
      "repo",
    ]);
  });

  it.each(["//wsl$/Ubuntu", "//wsl.localhost/Ubuntu", "//server/share"])(
    "distinguishes case-sensitive directories below %s",
    (share) => {
      const home = `${share}/home/me`;
      const cwd = `${share}/home/ME/repo`;
      expect(shape(cwd, home)[0].isHome).toBe(false);
      expect(shape(cwd, home).at(-1)?.fullPath).toBe(cwd);
      expect(shape(`${home}/Repo`, home).at(-1)?.fullPath).toBe(`${home}/Repo`);
    },
  );

  it("keeps a trailing home separator from hiding the home prefix", () => {
    expect(
      shape("C:/Users/Me/src", "c:\\users\\me\\").map((s) => s.label),
    ).toEqual(["~", "src"]);
    expect(shape("/usr/bin", "/").map((s) => s.label)).toEqual([
      "~",
      "usr",
      "bin",
    ]);
    expect(shape("/usr/bin", "")[0].label).toBe("/");
  });

  it("builds unix absolute paths from the / root", () => {
    expect(shape("/usr/local/bin", null)).toEqual([
      { label: "/", fullPath: "/", isHome: false },
      { label: "usr", fullPath: "/usr", isHome: false },
      { label: "local", fullPath: "/usr/local", isHome: false },
      { label: "bin", fullPath: "/usr/local/bin", isHome: false },
    ]);
  });

  it("uses the drive letter as the root on Windows paths", () => {
    expect(shape("C:/Users/me/proj", null)).toEqual([
      { label: "C:", fullPath: "C:/", isHome: false },
      { label: "Users", fullPath: "C:/Users", isHome: false },
      { label: "me", fullPath: "C:/Users/me", isHome: false },
      { label: "proj", fullPath: "C:/Users/me/proj", isHome: false },
    ]);
  });

  it("keeps a UNC share as one root segment", () => {
    expect(shape("\\\\server\\share\\project\\src", null)).toEqual([
      { label: "//server/share", fullPath: "//server/share", isHome: false },
      { label: "project", fullPath: "//server/share/project", isHome: false },
      { label: "src", fullPath: "//server/share/project/src", isHome: false },
    ]);
    expect(shape("//server/share", null)).toEqual([
      { label: "//server/share", fullPath: "//server/share", isHome: false },
    ]);
  });

  it("normalizes backslash separators", () => {
    expect(shape("C:\\Users\\me\\proj", null).map((s) => s.label)).toEqual([
      "C:",
      "Users",
      "me",
      "proj",
    ]);
  });

  it("returns just the root for a bare drive or /", () => {
    expect(shape("C:/", null)).toEqual([
      { label: "C:", fullPath: "C:/", isHome: false },
    ]);
    expect(shape("/", null)).toEqual([
      { label: "/", fullPath: "/", isHome: false },
    ]);
  });
});
