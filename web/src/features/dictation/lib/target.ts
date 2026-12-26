/** Where the words go. False when that place is gone. */
export type Target = (text: string) => boolean;

/** A place, and the terminal it is, where Claude may listen itself. */
export type Place = { write: Target; pty?: number };

type Terminal =
  | { typeText?(text: string): boolean; readonly ptyId?: number }
  | undefined;

const FIELD =
  'textarea, input:not([type]), input[type="text"], input[type="search"]';

export function fieldTarget(
  element: HTMLTextAreaElement | HTMLInputElement,
): Target {
  // The same field may show another draft by the time the words arrive.
  const draft = element.dataset.draft;
  return (text) => {
    if (
      !element.isConnected ||
      element.disabled ||
      element.readOnly ||
      element.dataset.draft !== draft
    )
      return false;
    const start = element.selectionStart ?? element.value.length;
    const before = element.value.slice(0, start);
    element.setRangeText(
      before && !/\s$/.test(before) ? ` ${text}` : text,
      start,
      element.selectionEnd ?? start,
      "end",
    );
    element.dispatchEvent(
      new InputEvent("input", { bubbles: true, inputType: "insertText" }),
    );
    return true;
  };
}

/** Editors take a paste, wherever the keyboard is by then. */
const editor =
  (element: Element): Target =>
  (text) => {
    if (!element.isConnected) return false;
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", text);
    return !element.dispatchEvent(
      new ClipboardEvent("paste", {
        bubbles: true,
        cancelable: true,
        clipboardData,
      }),
    );
  };

/** What had the keyboard when the person began to speak. */
export function placeOf(element: Element | null, terminal: Terminal): Place {
  const inTerminal = element?.closest("[data-terminal-drop-leaf]");
  const inPalette = element?.closest('[role="dialog"], [role="combobox"]');
  if (element && !inTerminal && !inPalette) {
    if (element.matches(FIELD))
      return {
        write: fieldTarget(element as HTMLTextAreaElement | HTMLInputElement),
      };
    if (element.matches(".cm-content")) return { write: editor(element) };
  }
  // The space lets the next words follow.
  return {
    write: (text) => terminal?.typeText?.(`${text} `) ?? false,
    pty: terminal?.ptyId,
  };
}
