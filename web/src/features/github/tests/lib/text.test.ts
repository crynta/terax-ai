import { expect, it } from "vitest";
import { readable } from "../../lib/body";
import { itemAt, numbersIn } from "../../lib/links";
import { ago, checksText, mergeText } from "../../lib/words";
import { check, pull } from "../data";

it("knows the addresses of pull requests and issues, and no others", () => {
  const repo = { host: "github.com", owner: "ada", name: "harbor.js" };
  for (const rest of ["pull/12", "issues/12", "pull/12/files#diff-1"])
    expect(itemAt(`https://github.com/ada/harbor.js/${rest}`)).toEqual({
      repo,
      number: 12,
    });
  expect(itemAt("https://git.acme.dev/a/b/pull/3")?.repo.host).toBe(
    "git.acme.dev",
  );
  for (const address of [
    "https://github.com/ada/harbor/pulls",
    "https://github.com/ada/harbor/pull/0",
    "https://github.com/ada/harbor/pull/12abc",
    "https://github.com/../harbor/pull/12",
    "https://github.com/-ada$/harbor/pull/12",
    "https://me@github.com/ada/harbor/pull/12",
    "file:///ada/harbor/pull/12",
    "#12",
  ])
    expect(itemAt(address), address).toBeUndefined();
});

it("finds numbers in a text, but not colours, paths or anchors", () => {
  const numbers = (text: string) => numbersIn(text).map((hit) => hit.number);
  expect(numbers("merge #1731? (#2), closes #30.")).toEqual([1731, 2, 30]);
  expect(numbers("#012345 #12ab #0 a#1 page/#2 &#39; ##4 #1234567")).toEqual(
    [],
  );
  const [hit] = numbersIn("see #17!");
  expect([hit.start, hit.end]).toEqual([4, 7]);
});

it("takes the HTML out of a description and leaves code alone", () => {
  expect(
    readable(
      '<!-- say why -->\r\nOne<br>two\n\n\n\n<details><summary>More</summary>\n<b>bold</b></details>\n<img alt="A [cat]" src="https://x.dev/c.png">',
    ),
  ).toBe("One\ntwo\n\nMore\n\nbold\n\n[A cat](https://x.dev/c.png)");
  const code = "Use `<b>` here\n```html\n<!-- kept -->\n<p>\n```";
  expect(readable(code)).toBe(code);
  expect(readable('<img src="javascript:alert(1)">')).toBe("");
  expect(readable("a < b and c > d")).toBe("a < b and c > d");
});

it("sums the checks up in a few words", () => {
  const list = [
    check("a", "failed"),
    check("b", "running"),
    check("c", "passed"),
    check("d", "skipped"),
  ];
  const text = (from: number, state: "failed" | "running" | "passed") =>
    checksText({ state, list: list.slice(from), cut: false });
  expect(text(0, "failed")).toBe("1 of 3 checks failed");
  expect(text(1, "running")).toBe("1 of 2 checks running");
  expect(text(2, "passed")).toBe("1 check passed");
  expect(text(3, "passed")).toBe("Checks skipped");
  expect(checksText({ state: "failed", list, cut: true })).toContain("3+");
  expect(checksText({ state: "running", list: [], cut: false })).toBe(
    "Waiting for checks",
  );
});

it("says it is ready only when it can be merged and checks are green", () => {
  expect(mergeText(pull())?.text).toBe("Ready to merge");
  expect(mergeText(pull({ allowed: false }))?.text).toBe("No conflicts");
  const checks = {
    state: "failed" as const,
    list: [check("a", "failed")],
    cut: false,
  };
  expect(mergeText(pull({ checks }))?.text).toBe("No conflicts");
  expect(mergeText(pull({ mergeable: "conflicts" }))).toEqual({
    text: "Conflicts with main",
    tone: "bad",
  });
  expect(mergeText(pull({ mergeable: "no" }))).toBeUndefined();
});

it("tells how long ago something was", () => {
  const now = Date.parse("2026-03-10T12:00:00Z");
  expect(ago("2026-03-10T11:59:40Z", now)).toBe("just now");
  expect(ago("2026-03-10T09:00:00Z", now)).toBe("3 hours ago");
  expect(ago("2026-03-09T09:00:00Z", now)).toBe("yesterday");
  expect(ago("nonsense", now)).toBe("");
});
