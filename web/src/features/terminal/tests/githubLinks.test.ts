import { closeReview, reviewTarget } from "@/features/review/open";
import { flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  detectTerminalLinks,
  linkMatchers,
} from "../ghostty/core/terminalLinks";
import { ViewportLinkResolver } from "../ghostty/core/ViewportLinkResolver";
import { openTerminalLink } from "../openTerminalLink";

const native = vi.hoisted(() => ({ githubRepository: vi.fn() }));
const browse = vi.hoisted(() => vi.fn(async (_: string) => {}));
vi.mock("@/core/commands", () => ({ commands: native }));
vi.mock("@/core/external-link", () => ({ openExternalUrl: browse }));

const repo = { host: "github.com", owner: "ada", name: "harbor" };

beforeEach(() => {
  vi.clearAllMocks();
  native.githubRepository.mockResolvedValue(repo);
});
afterEach(() => {
  closeReview();
  flush();
});

it("links #123 only where the folder has a repository", () => {
  const text = "merge #17? https://a.dev/#18 src/a.ts#19";
  const numbers = (matchers = linkMatchers()) =>
    detectTerminalLinks(text, matchers)
      .map((link) => link.uri)
      .filter((uri) => uri.includes("github.com"));
  expect(numbers()).toEqual([]);
  expect(numbers(linkMatchers(repo))).toEqual([
    "https://github.com/ada/harbor/issues/17",
  ]);
});

it("finds the number under the pointer once the repository is known", () => {
  const cells = [..."see #17 ".padEnd(20)];
  let known: typeof repo | undefined;
  const resolver = new ViewportLinkResolver(
    {
      cols: 20,
      rows: 1,
      linkSource: () => ({
        cols: 20,
        rows: 1,
        revision: 1,
        origin: 0,
        cellCount: 20,
        linkIds: new Uint32Array(20),
        rowWrapped: new Uint8Array(1),
        hyperlinkAt: () => null,
        readLines: () => new Map([[0, { cells }]]),
      }),
    } as unknown as ConstructorParameters<typeof ViewportLinkResolver>[0],
    () => known,
  );
  expect(resolver.at(0, 5)).toBeNull();
  known = repo;
  expect(resolver.at(0, 5)?.uri).toBe(
    "https://github.com/ada/harbor/issues/17",
  );
  expect(resolver.at(0, 1)).toBeNull();
});

it("opens a pull request in the panel and other pages in the browser", async () => {
  const open = (uri: string) =>
    openTerminalLink(
      { kind: "url", uri, text: uri, segments: [] },
      { cwd: "/work", focus() {}, isCurrent: () => true },
      "space",
      { kind: "local" },
    );
  await open("https://github.com/ada/harbor/pull/17");
  flush();
  expect(reviewTarget()).toMatchObject({
    folder: "/work",
    item: { repo, number: 17 },
  });
  expect(browse).not.toHaveBeenCalled();
  await open("https://github.com/ada/harbor/releases");
  expect(browse).toHaveBeenCalledOnce();
});
