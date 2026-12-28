import type { GithubFound_Serialize, WorkspaceEnv } from "@/core/commands";
import { writeClipboardText } from "@/core/textClipboard";
import { Icon } from "@/ui/Icon";
import { toast } from "@/ui/toast";
import {
  ArrowDown01Icon,
  ArrowRight01Icon,
  Cancel01Icon,
  Search01Icon,
} from "@hugeicons/core-free-icons";
import { createSignal, For, Match, Show, Switch } from "solid-js";
import { createFound } from "./createFound";
import { openItem } from "./door";
import { CheckIcon, StateIcon } from "./icons";
import { createMine } from "./mine";
import "./github.css";

const FEW = 4;
const CLOSED = "terax.git.pulls-closed";
const [closed, setClosed] = createSignal(
  globalThis.localStorage?.getItem(CLOSED) === "1",
);
function fold() {
  const next = !closed();
  setClosed(next);
  localStorage.setItem(CLOSED, next ? "1" : "0");
}

type Shown = Pick<GithubFound_Serialize, "number"> &
  Partial<GithubFound_Serialize>;

/** The person's open pull requests, and a search for any other. */
export function PullSection(props: {
  folder?: string;
  env?: WorkspaceEnv | null;
  shown: boolean;
}) {
  const [all, setAll] = createSignal(false);
  /** Nothing while nobody searches. */
  const [query, setQuery] = createSignal<string>();
  const mine = createMine({
    folder: () => props.folder,
    env: () => props.env,
    shown: () => props.shown,
  });
  const found = createFound({
    query,
    folder: () => (props.shown ? props.folder : undefined),
    env: () => props.env,
  });
  const searching = () => query() !== undefined;
  const rows = (): readonly Shown[] =>
    query()?.trim()
      ? (found()?.hits ?? [])
      : all()
        ? mine.rows()
        : mine.rows().slice(0, FEW);
  const rest = () => (query()?.trim() ? 0 : mine.rows().length - FEW);
  const open = (number: number) => {
    const repo = (query()?.trim() ? found()?.repo : undefined) ?? mine.repo();
    if (repo) openItem({ repo, number }, props.folder);
  };
  let toggle: HTMLButtonElement | undefined;
  const leave = () => {
    setQuery(undefined);
    requestAnimationFrame(() => toggle?.focus());
  };
  return (
    <Switch>
      <Match when={mine.signedOut()}>
        {(host) => (
          <section class="gh-list" aria-label="Pull requests">
            <button
              type="button"
              class="gh-door"
              title={`Copy: gh auth login --hostname ${host()}`}
              onClick={() => {
                const command = `gh auth login --hostname ${host()}`;
                void writeClipboardText(command).then(() =>
                  toast("Copied", { description: command }),
                );
              }}
            >
              <span>Pull requests</span>
              <span>Sign in</span>
            </button>
          </section>
        )}
      </Match>
      <Match when={mine.repo()}>
        <section class="gh-list" aria-label="Pull requests">
          <div class="gh-top">
            <Show
              when={searching()}
              fallback={
                <>
                  <button
                    type="button"
                    class="gh-fold"
                    aria-expanded={closed() ? "false" : "true"}
                    onClick={fold}
                  >
                    Pull requests
                    <Show when={mine.rows().length}>
                      <span class="gh-count">{mine.rows().length}</span>
                    </Show>
                    <Icon
                      icon={closed() ? ArrowRight01Icon : ArrowDown01Icon}
                      size={12}
                      strokeWidth={1.75}
                    />
                  </button>
                  <button
                    ref={(element) => {
                      toggle = element;
                    }}
                    type="button"
                    class="gh-icon"
                    aria-label="Search pull requests and issues"
                    title="Search pull requests and issues"
                    onClick={() => setQuery("")}
                  >
                    <Icon icon={Search01Icon} size={13} strokeWidth={1.75} />
                  </button>
                </>
              }
            >
              <label class="gh-search">
                <Icon icon={Search01Icon} size={13} strokeWidth={1.75} />
                <input
                  ref={(input) => requestAnimationFrame(() => input.focus())}
                  type="text"
                  aria-label="Search pull requests and issues"
                  placeholder="Pull request or issue"
                  spellcheck={false}
                  autocomplete="off"
                  value={query() ?? ""}
                  onInput={(event) => setQuery(event.currentTarget.value)}
                  onKeyDown={(event) => {
                    if (event.isComposing) return;
                    if (event.key === "Escape") {
                      event.stopPropagation();
                      leave();
                    } else if (event.key === "Enter") {
                      const first = rows()[0];
                      if (first) open(first.number);
                    }
                  }}
                />
              </label>
              <button
                type="button"
                class="gh-icon"
                aria-label="Close the search"
                title="Close"
                onClick={leave}
              >
                <Icon icon={Cancel01Icon} size={13} strokeWidth={1.75} />
              </button>
            </Show>
          </div>
          <Show when={searching() || !closed()}>
            <For each={rows()} keyed={(row) => row.number}>
              {(row) => (
                <button
                  type="button"
                  class="gh-row"
                  title={row().title}
                  onClick={() => open(row().number)}
                >
                  <Show
                    when={row().state}
                    fallback={<span class="size-3.5 shrink-0" />}
                  >
                    {(state) => (
                      <StateIcon state={state()} pull={row().branch != null} />
                    )}
                  </Show>
                  <span class="truncate">
                    {row().title ?? "Pull request or issue"}
                  </span>
                  <span class="gh-dim">#{row().number}</span>
                  <Show when={row().checks}>
                    {(state) => <CheckIcon state={state()} />}
                  </Show>
                </button>
              )}
            </For>
            <Show when={found()?.hits.length === 0 && query()?.trim()}>
              <p class="gh-none">Nothing found</p>
            </Show>
            <Show when={rest() > 0}>
              <button
                type="button"
                class="gh-rest"
                aria-expanded={all() ? "true" : "false"}
                onClick={() => setAll((all) => !all)}
              >
                {all() ? "Show less" : `Show ${rest()} more`}
              </button>
            </Show>
          </Show>
        </section>
      </Match>
    </Switch>
  );
}
