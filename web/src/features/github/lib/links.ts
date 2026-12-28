import type { GithubRepo } from "@/core/commands";

export type ItemRef = { repo: GithubRepo; number: number };

export const PUBLIC_HOST = "github.com";

const PATH =
  /^\/([\w-][\w.-]*)\/([\w-][\w.-]*)\/(?:pull|issues)\/(\d{1,9})(?:\/|$)/;

/** The pull request or issue an address leads to. Its host is not checked. */
export function itemAt(address: string): ItemRef | undefined {
  let url: URL;
  try {
    url = new URL(address);
  } catch {
    return;
  }
  if (!/^https?:$/.test(url.protocol) || url.username || url.password) return;
  const [, owner, name, number] = PATH.exec(url.pathname) ?? [];
  if (!owner || Number(number) < 1) return;
  return { repo: { host: url.host, owner, name }, number: Number(number) };
}

export const addressOf = ({ repo, number }: ItemRef) =>
  `https://${repo.host}/${repo.owner}/${repo.name}/issues/${number}`;

export const nameOf = (repo: GithubRepo) =>
  `${repo.host}/${repo.owner}/${repo.name}`.toLowerCase();

export const sameItem = (a?: ItemRef, b?: ItemRef) =>
  a === b ||
  (!!a && !!b && a.number === b.number && nameOf(a.repo) === nameOf(b.repo));

// No leading zero, and nothing that is part of a word, a path or a colour.
const NUMBER = /(^|[^\w#&/.-])#([1-9]\d{0,5})(?![\w-])/g;

/** Where `#123` stands in a text. */
export const numbersIn = (text: string) =>
  [...text.matchAll(NUMBER)].map((match) => ({
    start: match.index + match[1].length,
    end: match.index + match[0].length,
    number: Number(match[2]),
  }));
