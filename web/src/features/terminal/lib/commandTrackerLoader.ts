import { setCommandsEnded, setRunningPrograms } from "./runningPrograms";

type Tracker = ReturnType<
  typeof import("./commandTracker").createCommandTracker
>;

let tracker: Tracker | undefined;
let pending: Map<number, () => void> | undefined;

export function commandStarted(...args: Parameters<Tracker["commandStarted"]>) {
  if (tracker) return tracker.commandStarted(...args);
  const [leafId, command] = args;
  if (!command) {
    pending?.delete(leafId);
    return;
  }
  // While the module loads, retain only the current command of each live pane.
  if (!pending) {
    pending = new Map();
    void import("./commandTracker").then(
      (loaded) => {
        tracker = loaded.createCommandTracker(setRunningPrograms);
        const starts = pending;
        pending = undefined;
        starts?.forEach((start) => {
          start();
        });
      },
      () => {
        pending = undefined;
      },
    );
  }
  pending.set(leafId, () => tracker?.commandStarted(...args));
}

export function commandEnded(leafId: number) {
  tracker?.commandEnded(leafId);
  pending?.delete(leafId);
  setCommandsEnded((count) => count + 1);
}
