/** The terminal writers the phone's typed text goes through. Each says whether it took the text. */
export type SendIO = {
  /** The shared command editor shows a prompt, so a submission goes through it. */
  atPrompt(leaf: number): boolean;
  submit(leaf: number, text: string): boolean;
  /** Pastes text and, when asked, its Enter in one write taken whole or not at all. */
  paste(leaf: number, text: string, enter: boolean): boolean;
  write(leaf: number, data: string): boolean;
};

/** `sent`: all of it reached the terminal. `refused`: none of it did, so the phone may send it again. */
export type SendOutcome = "sent" | "refused";

/**
 * Types the phone's text into a terminal, the way local typing would, in one write taken whole
 * or not at all, so a send never ends half done.
 */
export function sendText(
  io: SendIO,
  leaf: number,
  text: string,
  enter: boolean,
): SendOutcome {
  if (enter && io.atPrompt(leaf)) {
    return io.submit(leaf, text) ? "sent" : "refused";
  }
  if (text.includes("\n")) {
    return io.paste(leaf, text, enter) ? "sent" : "refused";
  }
  return io.write(leaf, enter ? `${text}\r` : text) ? "sent" : "refused";
}
