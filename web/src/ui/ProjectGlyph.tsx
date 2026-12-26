import { commands } from "@/core/commands";
import { convertFileSrc } from "@tauri-apps/api/core";
import { createEffect, createSignal, Show } from "solid-js";
import { FolderIcon } from "./FileIcon";

// One lookup and grant per mounted checkout. A picker path is only a hint.
const lookups = new Map<
  string,
  {
    result: Promise<[string, string] | null>;
    users: number;
  }
>();

export function ProjectGlyph(props: {
  name: string;
  icon?: string | null;
  root?: string;
}) {
  const root = () => (props.icon === null ? undefined : props.root);
  const [resolved, setResolved] = createSignal<{ root: string; url: string }>();
  createEffect(root, (key) => {
    setResolved(undefined);
    if (!key || /^[\\/]{2}/.test(key)) return;
    const item = lookups.get(key) ?? {
      users: 0,
      result: commands.workspaceProjectIcon(key).catch(() => null),
    };
    lookups.set(key, item);
    item.users++;
    let active = true;
    item.result.then((grant) => {
      if (!active || !Array.isArray(grant)) return;
      const [path, token] = grant;
      setResolved({
        root: key,
        url: `${convertFileSrc(path)}?token=${encodeURIComponent(token)}`,
      });
    });
    return () => {
      active = false;
      if (--item.users) return;
      lookups.delete(key);
      item.result.then((grant) => {
        if (Array.isArray(grant))
          void commands.assetRevoke(grant[1]).catch(console.error);
      });
    };
  });
  return (
    <Show
      when={resolved()?.root === root() && resolved()?.url}
      fallback={<FolderIcon name={props.name} width={16} height={16} />}
    >
      {(url) => (
        <img
          src={url()}
          alt=""
          class="size-4 rounded-[3px] object-contain"
          onError={() => setResolved(undefined)}
        />
      )}
    </Show>
  );
}
