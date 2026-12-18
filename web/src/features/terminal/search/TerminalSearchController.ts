import type { SearchResult } from "@/core/searchTarget";

export interface TerminalSearchController {
  onMatches?: (matches: SearchResult | undefined) => void;
  snapshot(): { readonly query: string };
  findNext(query: string): boolean;
  findPrevious(query: string): boolean;
  clearDecorations(): void;
}
