import { IS_WINDOWS } from "@/core/platform";
import { Icon } from "@/ui/Icon";
import {
  AiBrowserIcon,
  GitPullRequestIcon,
  HierarchyIcon,
  KeyboardIcon,
  MessageEdit02Icon,
  Target02Icon,
} from "@hugeicons/core-free-icons";
import { For, Show } from "solid-js";
import { AgentsScene } from "./scenes/Agents";
import { FollowScene } from "./scenes/Follow";
import { GitScene } from "./scenes/Git";
import { KeysScene } from "./scenes/Keys";
import { ReviewScene } from "./scenes/Review";
import { SessionsScene } from "./scenes/Sessions";

export const TOUR = [
  {
    name: "Agents",
    text: "Every Claude Code and Codex session, also the ones you began elsewhere.",
    icon: AiBrowserIcon,
    scene: SessionsScene,
  },
  {
    name: "Orchestration",
    text: "They hand each other work and report back. You answer when one waits.",
    icon: HierarchyIcon,
    scene: AgentsScene,
  },
  {
    name: "Follow",
    text: "The code moves along while an agent writes it.",
    icon: Target02Icon,
    scene: FollowScene,
  },
  {
    name: "Review",
    text: "Comment on a line and the agent changes it.",
    icon: MessageEdit02Icon,
    scene: ReviewScene,
  },
  {
    name: "Git and GitHub",
    text: "From the first change to the merged pull request.",
    icon: GitPullRequestIcon,
    scene: GitScene,
  },
  {
    name: "Keyboard",
    text: "Nearly everything has a key. Try them here.",
    icon: KeyboardIcon,
    scene: KeysScene,
  },
  // Agents cannot start each other on Windows yet.
].filter((part) => !IS_WINDOWS || part.scene !== AgentsScene);

/** What to know, each part to try with invented work. */
export function Tour(props: { at: number; onPick: (at: number) => void }) {
  const move = (event: KeyboardEvent) => {
    const by = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (!by) return;
    event.preventDefault();
    const next = (props.at + by + TOUR.length) % TOUR.length;
    props.onPick(next);
    const list = event.currentTarget as HTMLElement;
    list.querySelectorAll<HTMLElement>("[role=tab]")[next]?.focus();
  };
  return (
    <div class="wl-tour">
      <div
        role="tablist"
        aria-label="Features"
        aria-orientation="vertical"
        onKeyDown={move}
      >
        <For each={TOUR}>
          {(part, index) => (
            <button
              type="button"
              role="tab"
              id={`wl-tab-${index()}`}
              aria-controls="wl-stage"
              aria-selected={props.at === index() ? "true" : "false"}
              tabindex={props.at === index() ? 0 : -1}
              onClick={() => props.onPick(index())}
            >
              <Icon icon={part.icon} size={17} strokeWidth={1.75} />
              <span>
                {part.name}
                <Show when={props.at === index()}>
                  <small>{part.text}</small>
                </Show>
              </span>
            </button>
          )}
        </For>
      </div>
      <div
        id="wl-stage"
        class="wl-stage"
        role="tabpanel"
        aria-labelledby={`wl-tab-${props.at}`}
      >
        <Show when={TOUR[props.at]} keyed>
          {(part) => <part.scene />}
        </Show>
      </div>
    </div>
  );
}
