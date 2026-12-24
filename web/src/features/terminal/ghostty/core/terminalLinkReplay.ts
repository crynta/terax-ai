import type { GhosttyTerminalModelApi } from "../GhosttyTerminalModel";
import type { LinkUnderlineGeometry } from "./LinkUnderlineOverlay";
import type { TerminalLinkHit } from "./terminalLinks";

export type LazyTerminalLinksOptions = {
  readonly target: HTMLElement;
  readonly keyTarget: Pick<Window, "addEventListener" | "removeEventListener">;
  /** Whether the platform's link modifier (Cmd, or Ctrl elsewhere) is down. */
  readonly isModifier: (event: {
    readonly metaKey: boolean;
    readonly ctrlKey: boolean;
  }) => boolean;
  readonly model: Pick<
    GhosttyTerminalModelApi,
    "linkSource" | "cols" | "rows" | "modes" | "revision" | "viewportOriginLine"
  >;
  /** The pane's scrollbar; the pointer over it belongs to the scrollbar. */
  readonly scrollbar: Node;
  readonly geometry: () => LinkUnderlineGeometry;
  readonly onActivate: (hit: TerminalLinkHit) => void;
  /** Where the shell is, which gives `#123` its repository. */
  readonly folder?: () => string | null;
};

/** What the lazily loaded link machinery offers its owner. */
export interface ActiveTerminalLinks {
  /** Takes over a pointer or key event that happened while this loaded. */
  ingest(event: Event): void;
  invalidate(): void;
  dispose(): void;
}

/** A queued click only belongs to the content and geometry it was made on. */
export function terminalLinkReplayStamp(
  options: LazyTerminalLinksOptions,
): string {
  const rect = options.target.getBoundingClientRect();
  const geometry = options.geometry();
  return [
    options.model.revision(),
    options.model.viewportOriginLine(),
    rect.left,
    rect.top,
    rect.width,
    rect.height,
    geometry.cellWidth,
    geometry.cellHeight,
    geometry.shiftY,
  ].join(",");
}
