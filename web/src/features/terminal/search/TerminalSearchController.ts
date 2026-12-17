import type { SearchResult } from "@/core/searchTarget";

export interface TerminalSearchController {
  onMatches?: (matches: SearchResult | undefined) => void;
  findNext(query: string): boolean;
  findPrevious(query: string): boolean;
  clearDecorations(): void;
}
