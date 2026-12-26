import {
  peekFileIconUrl,
  peekFolderIconUrl,
  subscribeFileIcons,
} from "@/core/file-icons/iconResolver";
import { cn } from "@/core/utils";
import type { JSX } from "@solidjs/web";
import { createSignal, omit, onSettled, Show, untrack } from "solid-js";

type ImageProps = Omit<JSX.IntrinsicElements["img"], "src" | "alt">;

function IconSlot(
  props: ImageProps & { resolve: () => string; fallback?: boolean },
) {
  const [revision, setRevision] = createSignal(0);
  const fade = untrack(() => !props.resolve());
  const url = () => {
    revision();
    return props.resolve();
  };
  const rest = omit(props, "resolve", "fallback", "class", "onError");
  const length = (size: ImageProps["width"]) =>
    typeof size === "number"
      ? `${size}px`
      : typeof size === "string"
        ? size
        : undefined;

  onSettled(() => {
    const unsubscribe = subscribeFileIcons(() =>
      setRevision((value) => value + 1),
    );
    setRevision((value) => value + 1);
    return unsubscribe;
  });

  return (
    <Show
      when={url()}
      fallback={
        <span
          aria-hidden="true"
          class={cn("block", props.class)}
          style={{ width: length(props.width), height: length(props.height) }}
        />
      }
    >
      {(src) => (
        <img
          {...rest}
          src={src()}
          alt=""
          class={cn("terax-file-icon", props.class, fade && "terax-icon-in")}
          onError={(event) => {
            const image = event.currentTarget;
            if (props.fallback && image.dataset.fallback !== src()) {
              image.dataset.fallback = src();
              image.src = peekFileIconUrl("dummy.txt");
            }
            const handler = props.onError;
            if (typeof handler === "function") handler(event);
            else handler?.[0](handler[1], event);
          }}
        />
      )}
    </Show>
  );
}

export function FileIcon(props: ImageProps & { name: string }) {
  return (
    <IconSlot
      {...omit(props, "name")}
      resolve={() => peekFileIconUrl(props.name)}
      fallback
    />
  );
}

export function FolderIcon(
  props: ImageProps & { name: string; expanded?: boolean },
) {
  return (
    <IconSlot
      {...omit(props, "name", "expanded")}
      resolve={() => peekFolderIconUrl(props.name, !!props.expanded)}
    />
  );
}
