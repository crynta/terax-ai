import type { GhosttyTerminalEvent } from "@terax/ghostty-core/protocol";

/** How long a prompt may be held while its end marker has been seen before. */
export const PROMPT_PRESENTATION_WATCHDOG_MS = 1_000;
/** After one prompt that never ended: the marker is probably missing. */
export const PROMPT_PRESENTATION_SUSPECT_MS = 120;
/** After two in a row: stop holding prompts beyond one frame. */
export const PROMPT_PRESENTATION_MISSING_MS = 16;

const PROMPT_WAITS = [
  PROMPT_PRESENTATION_WATCHDOG_MS,
  PROMPT_PRESENTATION_SUSPECT_MS,
  PROMPT_PRESENTATION_MISSING_MS,
];

/**
 * Treats OSC 133 prompt boundaries as a presentation transaction. Parsing is
 * never delayed, but render notification waits for the matching prompt end so
 * multi-chunk prompts such as Starship do not expose intermediate clears.
 *
 * The wait is bounded by a watchdog that learns from the session. A shell
 * whose prompt framework drops the end marker would otherwise hold every
 * prompt for the full second; consecutive prompts that ended on the watchdog
 * shorten it, and any prompt that ends properly restores the full allowance.
 */
export class PromptPresentationGate {
  private watchdog: ReturnType<typeof setTimeout> | null = null;
  private awaitingEnd = false;
  private missedEnds = 0;

  constructor(private readonly release: () => void) {}

  get suppressed(): boolean {
    return this.watchdog !== null;
  }

  observe(event: GhosttyTerminalEvent): void {
    if (event.type === "prompt-start") {
      // A repeated start still belongs to the prompt already being held.
      if (this.suppressed) return;
      this.awaitingEnd = true;
      this.watchdog = setTimeout(() => {
        this.watchdog = null;
        this.missedEnds = Math.min(
          this.missedEnds + 1,
          PROMPT_WAITS.length - 1,
        );
        this.release();
      }, PROMPT_WAITS[this.missedEnds]);
      return;
    }
    if (event.type !== "prompt-end" && event.type !== "end-of-input") return;
    // A late end still proves the shell sends the marker.
    if (event.type === "prompt-end" && this.awaitingEnd) this.missedEnds = 0;
    this.awaitingEnd = false;
    if (this.watchdog === null) return;
    clearTimeout(this.watchdog);
    this.watchdog = null;
    this.release();
  }

  dispose(): void {
    if (this.watchdog !== null) clearTimeout(this.watchdog);
    this.watchdog = null;
    this.awaitingEnd = false;
  }
}
