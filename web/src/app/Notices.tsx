import { reportError } from "@/app/close";
import { commands, type Notice_Serialize } from "@/core/commands";
import { toast } from "@/ui/toast";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { createEffect, onCleanup } from "solid-js";

/** What Terax could not open or save. Each stays until it is read or over. */
export default function Notices(props: { items: readonly Notice_Serialize[] }) {
  const shown = new Set<string>();
  const read = (id: string) => {
    // Still in the set, so the person closed it and not Terax.
    if (shown.delete(id)) void commands.noticeDismiss(id).catch(console.error);
  };
  const over = (id: string) => {
    shown.delete(id);
    toast.dismiss(`notice:${id}`);
  };
  createEffect(
    () => props.items,
    (items) => {
      for (const id of [...shown])
        if (!items.some((item) => item.id === id)) over(id);
      for (const { id, title, text, path } of items) {
        if (shown.has(id)) continue;
        shown.add(id);
        toast.warning(title, {
          id: `notice:${id}`,
          description: text,
          duration: Number.POSITIVE_INFINITY,
          action: path
            ? {
                label: "Show file",
                onClick: () => {
                  read(id);
                  void revealItemInDir(path).catch(reportError);
                },
              }
            : undefined,
          onDismiss: () => read(id),
        });
      }
    },
  );
  onCleanup(() => [...shown].forEach(over));
  return null;
}
