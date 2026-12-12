export type SearchTarget = {
  kind: "terminal" | "editor" | "git-history";
  setQuery: (query: string) => void;
  clearQuery: () => void;
  findNext?: (query: string) => void;
  findPrevious?: (query: string) => void;
  focus: () => void;
};
