// Scope open, close and presentation requests to this load of the main page.
// The workspace and its terminal processes can outlive a page navigation.
export let terminalPage: number | null = null;

export function setTerminalPage(generation: number) {
  terminalPage = generation;
}
