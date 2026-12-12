export type SearchMatches = {
  query: string;
  /** One-based, or zero when no match is selected. */
  current: number;
  total: number;
  truncated?: boolean;
};

export type SearchTarget = {
  kind: "terminal" | "editor" | "git-history";
  setQuery: (query: string) => void;
  clearQuery: () => void;
  matches?: () => SearchMatches | undefined;
  findNext?: (query: string) => void;
  findPrevious?: (query: string) => void;
  focus: () => void;
};
