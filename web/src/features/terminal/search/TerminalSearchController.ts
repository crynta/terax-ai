import type { SearchMatches } from "@/core/searchTarget";

type TerminalSearchOptions = {
  readonly incremental?: boolean;
  readonly decorations?: {
    readonly matchBackground?: string;
    readonly activeMatchBackground?: string;
    readonly matchOverviewRuler?: string;
    readonly activeMatchColorOverviewRuler?: string;
  };
};

export interface TerminalSearchController {
  onMatches?: (matches: SearchMatches | undefined) => void;
  findNext(query: string, options?: TerminalSearchOptions): boolean;
  findPrevious(query: string, options?: TerminalSearchOptions): boolean;
  clearDecorations(): void;
}
