import { createSignal } from "solid-js";

/** Programs that have run for a while, by pane. */
export const [runningPrograms, setRunningPrograms] = createSignal<
  ReadonlyMap<number, string>
>(new Map());
/** Changes whenever a command ends in a pane that is on screen. */
export const [commandsEnded, setCommandsEnded] = createSignal(0);
