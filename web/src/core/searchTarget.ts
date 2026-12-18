export type SearchMatches = {
  query: string;
  /** One-based, or zero when no match is selected. */
  current: number;
  total: number;
  truncated?: boolean;
};

export type SearchResult = SearchMatches | { query: string; failed: true };

export type PaneSearchTarget = {
  kind: "terminal" | "git-history";
  /** An empty string clears the active search. */
  setQuery: (query: string) => void;
  matches?: () => SearchResult | undefined;
  navigate?: (backwards: boolean) => void;
  focus: () => void;
};

export type SearchTarget =
  | PaneSearchTarget
  | { kind: "editor"; open(): void; focus(): void };
