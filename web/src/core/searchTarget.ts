export type SearchMatches = {
  query: string;
  current: number;
  total: number;
  truncated?: boolean;
};

export type SearchResult = SearchMatches | { query: string; failed: true };

export type PaneSearchTarget = {
  kind: "terminal" | "git-history";
  setQuery: (query: string) => void;
  matches?: () => SearchResult | undefined;
  navigate?: (backwards: boolean) => void;
  focus: () => void;
};

export type SearchTarget =
  | PaneSearchTarget
  | { kind: "editor"; open(): void; focus(): void };
