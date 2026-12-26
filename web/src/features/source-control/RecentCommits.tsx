import {
  commands,
  type GitLogEntry,
  type OpenTab_Deserialize,
  type RemoteWebInfo,
  type WorkspaceEnv,
} from "@/core/commands";
import { onRepositoryChanged } from "@/core/gitChanges";
import { elapsed } from "@/features/agents/lib/agentList";
import {
  CommitDetail,
  type CommitFilesState,
} from "@/features/git-history/CommitDetail";
import { normalizeError } from "@/features/git-history/presentation";
import { Icon } from "@/ui/Icon";
import {
  ArrowDown01Icon,
  ArrowRight01Icon,
  Clock01Icon,
  CloudIcon,
} from "@hugeicons/core-free-icons";
import {
  createEffect,
  createSignal,
  flush,
  For,
  onCleanup,
  Show,
  untrack,
} from "solid-js";
import { MIN, NORMAL, settle } from "./section";
import "./commits.css";

const LIMIT = 40;
const CLOSED = "terax.git.commits-closed";
const [closed, setClosed] = createSignal(
  globalThis.localStorage?.getItem(CLOSED) === "1",
);
function fold(next = !closed()) {
  setClosed(next);
  localStorage.setItem(CLOSED, next ? "1" : "0");
}
const HEIGHT = "terax.git.commits-height";
const [height, setHeight] = createSignal(
  Number(globalThis.localStorage?.getItem(HEIGHT)) || NORMAL,
);
const ROW = 26;

/**
 * How many of the newest commits the other side does not have. Only a straight
 * line of commits says which ones these are.
 */
export function unpushed(commits: readonly GitLogEntry[], ahead: number) {
  for (let i = 0; i < ahead; i++) {
    const { parents } = commits[i] ?? {};
    if (parents?.length !== 1) return 0;
    if (commits[i + 1] && commits[i + 1].sha !== parents[0]) return 0;
  }
  return ahead;
}

type Picked = {
  commit: GitLogEntry;
  trigger: HTMLButtonElement;
};

/** The newest commits of the branch. One click shows what each changed. */
export function RecentCommits(props: {
  repo: string;
  env: WorkspaceEnv | null;
  /** Changes whenever the branch may have moved. */
  version: string;
  ahead: number;
  upstream?: string | null;
  /** How much the part above can give away. */
  spare(): number;
  onOpen(tab: Extract<OpenTab_Deserialize, { kind: "gitCommitFile" }>): void;
  onHistory?(): void;
}) {
  const [commits, setCommits] = createSignal<readonly GitLogEntry[]>();
  const [now, setNow] = createSignal(Date.now());
  const [picked, setPicked] = createSignal<Picked>();
  const [files, setFiles] = createSignal<CommitFilesState>();
  const [remote, setRemote] = createSignal<RemoteWebInfo | null>(null);
  const [spot, setSpot] = createSignal(0);
  const timer = setInterval(() => setNow(Date.now()), 6e4);
  onCleanup(() => clearInterval(timer));
  let list: HTMLUListElement | undefined;
  let section!: HTMLElement;
  let asked = 0;
  const load = () => {
    const request = ++asked;
    commands.gitLog(props.repo, LIMIT, null, props.env).then(
      (next) => {
        if (request !== asked) return;
        setNow(Date.now());
        setCommits(next);
      },
      // A repository without a commit has nothing to list.
      () => request === asked && setCommits([]),
    );
  };
  onCleanup(() => void asked++);
  createEffect(
    () => props.version,
    () => untrack(load),
  );
  onCleanup(
    onRepositoryChanged((repo) => {
      if (repo === props.repo) load();
    }),
  );
  const refocus = () => load();
  window.addEventListener("focus", refocus);
  onCleanup(() => window.removeEventListener("focus", refocus));

  const local = () => unpushed(commits() ?? [], props.ahead);
  const here = () => Math.min(spot(), (commits()?.length ?? 1) - 1);

  let reading = 0;
  const read = async (sha: string) => {
    const request = ++reading;
    setFiles({ state: "loading" });
    let result: CommitFilesState;
    try {
      result = {
        state: "loaded",
        files: await commands.gitCommitFiles(props.repo, sha, props.env),
      };
    } catch (error) {
      result = { state: "error", message: normalizeError(error) };
    }
    if (request === reading) setFiles(result);
  };
  onCleanup(() => void reading++);
  function pick(commit: GitLogEntry, trigger: HTMLButtonElement) {
    if (picked()?.commit.sha === commit.sha) return void setPicked(undefined);
    setPicked({ commit, trigger });
    void read(commit.sha);
    if (!remote())
      commands.gitHistoryRemoteWeb(props.repo, props.env).then(
        (info) => setRemote(info),
        () => {},
      );
  }
  function onKeyDown(event: KeyboardEvent) {
    const last = (commits()?.length ?? 0) - 1;
    const next = {
      ArrowDown: here() + 1,
      ArrowUp: here() - 1,
      Home: 0,
      End: last,
    }[event.key];
    if (next === undefined || last < 0) return;
    event.preventDefault();
    const index = Math.max(0, Math.min(last, next));
    setSpot(index);
    list?.querySelectorAll<HTMLElement>("button")[index]?.focus();
  }

  const [most, setMost] = createSignal(NORMAL);
  const [dragging, setDragging] = createSignal(false);
  /** The window may leave less room than the person once chose. */
  const measure = () => {
    setMost(Math.max(MIN, section.offsetHeight + props.spare()));
    return section.offsetHeight;
  };
  const apply = (wanted: number) => {
    const next = settle(wanted, untrack(most));
    setClosed(next === undefined);
    if (next !== undefined) setHeight(next);
  };
  const keep = () => {
    localStorage.setItem(HEIGHT, String(untrack(height)));
    fold(untrack(closed));
  };
  let stop: (() => void) | undefined;
  onCleanup(() => stop?.());
  function drag(event: PointerEvent) {
    if (event.button !== 0 || stop) return;
    event.preventDefault();
    const from = measure();
    flush();
    // The page may be zoomed.
    const drawn = section.getBoundingClientRect().height;
    const scale = drawn ? from / drawn : 1;
    const start = event.clientY;
    const id = event.pointerId;
    const before = [untrack(height), untrack(closed)] as const;
    const on = new AbortController();
    const options = { signal: on.signal, capture: true };
    document.body.style.cursor = "ns-resize";
    setDragging(true);
    stop = () => {
      on.abort();
      stop = undefined;
      document.body.style.cursor = "";
      setDragging(false);
      flush();
      // Opening it again brings back the height it had before.
      if (untrack(closed)) setHeight(before[0]);
      flush();
      keep();
    };
    const move = (next: PointerEvent) => {
      if (next.pointerId === id) apply(from + (start - next.clientY) * scale);
    };
    const end = (next: PointerEvent) => {
      if (next.pointerId === id) stop?.();
    };
    window.addEventListener("pointermove", move, options);
    window.addEventListener("pointerup", end, options);
    window.addEventListener("pointercancel", end, options);
    window.addEventListener("blur", () => stop?.(), options);
    window.addEventListener(
      "keydown",
      (key) => {
        if (key.key !== "Escape") return;
        key.preventDefault();
        key.stopPropagation();
        setHeight(before[0]);
        setClosed(before[1]);
        stop?.();
      },
      options,
    );
  }
  function resizeKey(event: KeyboardEvent) {
    const now = measure();
    flush();
    const next = {
      ArrowUp: closed() ? MIN : now + ROW,
      ArrowDown: closed() || now <= MIN ? 0 : now - ROW,
      Home: MIN,
      End: Number.MAX_SAFE_INTEGER,
      Enter: closed() ? height() : 0,
    }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    apply(next);
    flush();
    keep();
  }

  return (
    <Show when={commits()?.length}>
      <section
        ref={(element) => {
          section = element;
        }}
        class="commits"
        aria-label="Commits"
        data-closed={closed() ? "" : undefined}
        style={{ "--height": `${height()}px` }}
      >
        {/* biome-ignore lint/a11y/useSemanticElements: A rule cannot be moved. */}
        <div
          class="commits-edge"
          role="separator"
          tabindex={0}
          aria-label="Height of the commits"
          aria-orientation="horizontal"
          aria-valuemin={0}
          aria-valuemax={Math.max(most(), height())}
          aria-valuenow={closed() ? 0 : height()}
          data-active={dragging() ? "" : undefined}
          onPointerDown={drag}
          onDblClick={() => {
            measure();
            flush();
            apply(NORMAL);
            flush();
            keep();
          }}
          onFocus={measure}
          onKeyDown={resizeKey}
        />
        <div class="commits-top">
          <button
            type="button"
            aria-expanded={closed() ? "false" : "true"}
            onClick={() => fold()}
          >
            Commits
            <Icon
              icon={closed() ? ArrowRight01Icon : ArrowDown01Icon}
              size={12}
              strokeWidth={1.75}
            />
          </button>
          <Show when={props.onHistory}>
            <button
              type="button"
              aria-label="Commit history"
              title="Commit history"
              onClick={() => props.onHistory?.()}
            >
              <Icon icon={Clock01Icon} size={13} strokeWidth={1.75} />
            </button>
          </Show>
        </div>
        <Show when={!closed()}>
          <ul
            ref={(element) => {
              list = element;
            }}
            onKeyDown={onKeyDown}
          >
            <For each={commits()} keyed={(commit) => commit.sha}>
              {(commit, index) => (
                <li>
                  <Show
                    when={index() > 0 && index() === local() && props.upstream}
                  >
                    {(upstream) => (
                      <div class="commits-remote">
                        <Icon icon={CloudIcon} size={13} strokeWidth={1.75} />
                        <span>{upstream()}</span>
                      </div>
                    )}
                  </Show>
                  <button
                    type="button"
                    tabindex={here() === index() ? 0 : -1}
                    data-local={index() < local() ? "" : undefined}
                    aria-haspopup="dialog"
                    aria-expanded={
                      picked()?.commit.sha === commit().sha ? "true" : "false"
                    }
                    title={[
                      commit().subject,
                      commit().author,
                      index() < local() && "Not pushed yet",
                    ]
                      .filter(Boolean)
                      .join("\n")}
                    onClick={(event) => {
                      setSpot(index());
                      pick(commit(), event.currentTarget);
                    }}
                  >
                    <i aria-hidden="true" />
                    <span>{commit().subject || commit().shortSha}</span>
                    <Show when={index() < local()}>
                      <span class="sr-only">, not pushed yet</span>
                    </Show>
                    <small>
                      {elapsed(commit().timestampSecs * 1000, now()) || "now"}
                    </small>
                  </button>
                </li>
              )}
            </For>
          </ul>
        </Show>
      </section>
      <Show when={picked()} keyed>
        {(selected) => (
          <CommitDetail
            commit={selected.commit}
            trigger={selected.trigger}
            files={files()}
            remote={remote()}
            onClose={() => setPicked(undefined)}
            onRetry={() => void read(selected.commit.sha)}
            onOpenFile={(file) => {
              props.onOpen({
                kind: "gitCommitFile",
                repoRoot: props.repo,
                sha: selected.commit.sha,
                shortSha: selected.commit.shortSha,
                subject: selected.commit.subject,
                path: file.path,
                originalPath: file.originalPath,
              });
              setPicked(undefined);
            }}
          />
        )}
      </Show>
    </Show>
  );
}
