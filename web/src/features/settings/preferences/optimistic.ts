import { createEffect, createSignal } from "solid-js";

export function optimisticPreference<T extends string | number>(
  saved: () => T,
  commit: (value: T) => void | Promise<void>,
) {
  const [pending, setPending] = createSignal<{ value: T }>();
  let revision = 0;
  createEffect(
    () => pending()?.value === saved(),
    (savedPending) => {
      if (savedPending) setPending(undefined);
    },
  );
  return {
    value: () => pending()?.value ?? saved(),
    change(value: T) {
      const changed = ++revision;
      setPending({ value });
      void commit(value)?.catch(() => {
        if (changed === revision) setPending(undefined);
      });
    },
  };
}
