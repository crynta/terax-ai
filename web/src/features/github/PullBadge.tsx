import { Show } from "solid-js";
import { openItem } from "./door";
import { StateIcon } from "./icons";
import { createMine } from "./mine";
import "./github.css";

/** The open pull request of a branch, for a row that is a button itself. */
export function PullBadge(props: { folder?: string | null; branch: string }) {
  const mine = createMine({ folder: () => props.folder, shown: () => true });
  const pull = () => mine.rows().find(({ branch }) => branch === props.branch);
  return (
    <Show when={pull()}>
      {(pull) => (
        // biome-ignore lint/a11y/noStaticElementInteractions: A shortcut for the pointer. The Git panel and the palette have it for the keyboard.
        // biome-ignore lint/a11y/useKeyWithClickEvents: See above.
        <span
          class="gh-badge"
          title={pull().title}
          onClick={(event) => {
            const repo = mine.repo();
            if (!repo) return;
            event.stopPropagation();
            openItem({ repo, number: pull().number }, props.folder);
          }}
        >
          <StateIcon state={pull().state} pull size={12} />#{pull().number}
        </span>
      )}
    </Show>
  );
}
