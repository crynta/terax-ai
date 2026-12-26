import {
  PAGES,
  type PageId,
  SETTINGS,
  type SettingEntry,
  settingEntry,
  type SettingId,
} from "./catalog";

export type SearchItem = {
  /** Matches `data-setting` on the row, or a page id. */
  id: string;
  page: PageId;
  label: string;
  text?: string;
  words?: string;
};

const ids = Object.keys(SETTINGS) as SettingId[];

const ITEMS: SearchItem[] = [
  ...(Object.keys(PAGES) as PageId[]).map((page) => ({
    id: page,
    page,
    label: PAGES[page].label,
    words: PAGES[page].words,
  })),
  ...ids.map((id) => {
    const { page, label, text, words }: SettingEntry = settingEntry(id);
    return { id, page, label, text, words };
  }),
];

const split = (value = "") =>
  value
    .toLowerCase()
    .split(/[^\p{L}\p{N}#.+-]+/u)
    .filter(Boolean);

function oneOff(a: string, b: string) {
  let i = 0;
  while (i < a.length && a[i] === b[i]) i++;
  const x = a.slice(i);
  const y = b.slice(i);
  return (
    x.slice(1) === y.slice(1) ||
    x.slice(1) === y ||
    x === y.slice(1) ||
    (x[0] === y[1] && x[1] === y[0] && x.slice(2) === y.slice(2))
  );
}

/** One added, missing or swapped letter at the start of a word. */
const nearly = (typed: string, word: string) =>
  typed.length > 4 &&
  [0, 1, -1].some((more) => oneOff(typed, word.slice(0, typed.length + more)));

function score(item: SearchItem, tokens: readonly string[], loose: boolean) {
  const label = split(item.label);
  const words = split(item.words);
  const rest = [...split(item.text), ...split(PAGES[item.page].label)];
  const fits = (list: string[], token: string) =>
    list.some((word) => (loose ? nearly(token, word) : word.startsWith(token)));
  let total = 0;
  for (const token of tokens) {
    if (fits(label, token)) total += label[0]?.startsWith(token) ? 12 : 8;
    else if (words.includes(token)) total += 6;
    else if (fits(words, token)) total += 4;
    else if (fits(rest, token)) total += 1;
    else return 0;
  }
  return item.label.toLowerCase() === tokens.join(" ") ? total + 20 : total;
}

export function searchSettings(
  query: string,
  extra: readonly SearchItem[] = [],
  limit = 12,
): SearchItem[] {
  const tokens = split(query);
  if (!tokens.length) return [];
  const all = [...ITEMS, ...extra];
  const rank = (loose: boolean) =>
    all
      .map((item) => ({ item, points: score(item, tokens, loose) }))
      .filter(({ points }) => points > 0)
      .sort((a, b) => b.points - a.points)
      .slice(0, limit)
      .map(({ item }) => item);
  const exact = rank(false);
  return exact.length ? exact : rank(true);
}
