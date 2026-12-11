import { type Accessor, createMemo, createSignal } from "solid-js";

export function menuPresence<T>(read: Accessor<T | undefined>) {
  const [exited, setExited] = createSignal<symbol>();
  const present = createMemo<{ value: T; exit?: symbol } | undefined>(
    (previous) => {
      const value = read();
      if (value !== undefined) return { value };
      const lastExit = exited();
      if (
        !previous ||
        (previous.exit !== undefined && previous.exit === lastExit)
      )
        return;
      return previous.exit
        ? previous
        : { value: previous.value, exit: Symbol() };
    },
  );
  const finish = () => {
    const exit = present()?.exit;
    if (!exit || read() !== undefined) return false;
    setExited(exit);
    return true;
  };
  return [present, finish] as const;
}
