import type {
  GithubCheck_Serialize,
  GithubItem_Serialize,
} from "@/core/commands";
import { openExternalUrl } from "@/core/external-link";
import { Icon } from "@/ui/Icon";
import {
  ArrowDown01Icon,
  ArrowRight01Icon,
  ArrowUpRight01Icon,
  GitMergeConflictIcon,
  GitMergeIcon,
} from "@hugeicons/core-free-icons";
import { createSignal, For, Show } from "solid-js";
import type { ItemDoor } from "./door";
import { CheckIcon } from "./icons";
import { ago, checksText, mergeText } from "./lib/words";
import { Text } from "./Text";

/** What it is, before any file: title, branches, checks and what it says. */
export function ItemHead(props: {
  item: GithubItem_Serialize;
  items: ItemDoor;
}) {
  const [open, setOpen] = createSignal(false);
  const pull = () => props.item.pull;
  const checks = () => pull()?.checks;
  /** Passed ones are no news. */
  const news = () =>
    (checks()?.list ?? []).filter(
      ({ state }) => state === "failed" || state === "running",
    );
  const merge = () => {
    const here = pull();
    return here && mergeText(here);
  };
  const head = () => {
    const { from, head } = pull() ?? {};
    return from ? `${from}:${head}` : head;
  };
  return (
    <section class="gh-head" aria-label="About it">
      <h2>{props.item.title}</h2>
      <p class="gh-by">
        <span title={new Date(props.item.createdAt).toLocaleString("en")}>
          {props.item.author}, {ago(props.item.createdAt)}
        </span>
        <Show when={pull()}>
          {(pull) => (
            <span class="gh-branches" title={`${head()} into ${pull().base}`}>
              <bdi>{pull().base}</bdi>
              <span aria-hidden="true">←</span>
              <bdi>{head()}</bdi>
            </span>
          )}
        </Show>
      </p>
      <Show when={checks() || merge()}>
        <div class="gh-facts">
          <Show when={checks()}>
            {(checks) => (
              <Show
                when={news().length}
                fallback={
                  <span>
                    <CheckIcon state={checks().state} told />
                    {checksText(checks())}
                  </span>
                }
              >
                <button
                  type="button"
                  aria-expanded={open() ? "true" : "false"}
                  onClick={() => setOpen((open) => !open)}
                >
                  <CheckIcon state={checks().state} told />
                  {checksText(checks())}
                  <Icon
                    icon={open() ? ArrowDown01Icon : ArrowRight01Icon}
                    size={11}
                    strokeWidth={2}
                  />
                </button>
              </Show>
            )}
          </Show>
          <Show when={merge()}>
            {(merge) => (
              <span data-tone={merge().tone}>
                <Icon
                  icon={
                    merge().tone === "bad" ? GitMergeConflictIcon : GitMergeIcon
                  }
                  size={13}
                  strokeWidth={1.9}
                />
                {merge().text}
              </span>
            )}
          </Show>
        </div>
      </Show>
      <Show when={open() && news().length}>
        <ul class="gh-checks">
          <For each={news()}>{(check) => <Check check={check} />}</For>
        </ul>
      </Show>
      <Show when={props.item.body.trim()}>
        <Text body={props.item.body} items={props.items} short={!!pull()} />
      </Show>
    </section>
  );
}

const Check = (props: { check: GithubCheck_Serialize }) => (
  <li>
    <button
      type="button"
      disabled={!props.check.url}
      title={props.check.url ? "Open on GitHub" : undefined}
      onClick={() => {
        if (props.check.url) void openExternalUrl(props.check.url);
      }}
    >
      <CheckIcon state={props.check.state} />
      <span class="truncate">{props.check.name}</span>
      <Show when={props.check.workflow}>
        <span class="gh-dim truncate">{props.check.workflow}</span>
      </Show>
      <Show when={props.check.url}>
        <Icon icon={ArrowUpRight01Icon} size={12} strokeWidth={1.75} />
      </Show>
    </button>
  </li>
);
