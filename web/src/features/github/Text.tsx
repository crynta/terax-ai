import { loadChatMarkdown } from "@/features/chat";
import {
  createMemo,
  createSignal,
  Loading,
  lazy,
  onSettled,
  Show,
} from "solid-js";
import type { ItemDoor } from "./door";
import { readable } from "./lib/body";

const ChatMarkdown = lazy(loadChatMarkdown, { export: "ChatMarkdown" });

/** Text people wrote on GitHub. HTML never runs and nothing loads by itself. */
export function Text(props: {
  body: string;
  items: ItemDoor;
  short?: boolean;
}) {
  const text = createMemo(() => readable(props.body));
  const [open, setOpen] = createSignal(false);
  const [long, setLong] = createSignal(false);
  let box!: HTMLDivElement;
  onSettled(() => {
    const observer = new ResizeObserver(() =>
      setLong(box.scrollHeight > box.clientHeight + 4),
    );
    observer.observe(box);
    for (const child of box.children) observer.observe(child);
    const added = new MutationObserver(() => {
      for (const child of box.children) observer.observe(child);
    });
    added.observe(box, { childList: true });
    return () => {
      observer.disconnect();
      added.disconnect();
    };
  });
  const folded = () => props.short && !open();
  return (
    <div class="gh-text">
      <div
        ref={box}
        class="gh-words"
        data-folded={folded() ? "" : undefined}
        data-long={folded() && long() ? "" : undefined}
      >
        <Loading>
          <ChatMarkdown text={text()} items={props.items} />
        </Loading>
      </div>
      <Show when={props.short && (open() || long())}>
        <button
          type="button"
          class="gh-more"
          aria-expanded={open() ? "true" : "false"}
          onClick={() => setOpen((open) => !open)}
        >
          {open() ? "Less" : "More"}
        </button>
      </Show>
    </div>
  );
}
