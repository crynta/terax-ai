import {
  commands,
  type GitBranchEntry_Serialize,
  type WorkspaceEnv,
  type WorktreeEntry_Serialize,
  type WorktreeRemoveReport_Serialize,
} from "@/core/commands";
import { Icon } from "@/ui/Icon";
import { Popover } from "@/ui/Popover";
import { Spinner } from "@/ui/spinner";
import {
  Add01Icon,
  ArrowDown01Icon,
  Delete02Icon,
  Folder01Icon,
  FolderAddIcon,
  GitBranchIcon,
  Tick02Icon,
} from "@hugeicons/core-free-icons";
import { createMemo, createSignal, For, Show } from "solid-js";

type Row = {
  id: string;
  kind: "branch" | "tree" | "newBranch" | "newTree";
  name: string;
  path?: string;
  current?: boolean;
  main?: boolean;
};
type Mutate = (
  label: string,
  perform: (root: string, env: WorkspaceEnv | null) => Promise<string>,
) => Promise<unknown> | undefined;

const count = (n: number, one: string, many = `${one}s`) =>
  n ? `${n} ${n === 1 ? one : many}` : "";
const short = (branch?: string | null) => branch?.replace(/^refs\/heads\//, "");

/** What removing the folder would lose, in a few words. */
export function lossOf(report: WorktreeRemoveReport_Serialize) {
  if (report.blockers.includes("locked")) return "Locked";
  const losses = [
    count(report.dirtyTotal + report.untrackedCount, "changed file"),
    count(report.unmergedCommits, "commit", "commits"),
    count(report.ignoredTotal, "ignored file"),
  ].filter(Boolean);
  return losses.length
    ? `Kept: ${losses.join(", ")}`
    : "Kept: could not check everything";
}

/** Finds, opens, creates and removes branches and worktrees. */
export function BranchPicker(props: {
  repo: string;
  env: WorkspaceEnv | null;
  branch?: string;
  busy: boolean;
  mutate: Mutate;
  onOpen?(path: string): void;
}) {
  const [branches, setBranches] = createSignal<GitBranchEntry_Serialize[]>();
  const [trees, setTrees] = createSignal<WorktreeEntry_Serialize[]>([]);
  const [error, setError] = createSignal<string>();
  const [query, setQuery] = createSignal("");
  const [index, setIndex] = createSignal(0);
  const [kept, setKept] = createSignal<{ path: string; why: string }>();
  let request = 0;

  function load() {
    const id = ++request;
    const { repo, env } = props;
    setBranches(undefined);
    setTrees([]);
    setError(undefined);
    setKept(undefined);
    setQuery("");
    setIndex(0);
    commands.gitListBranches(repo, env).then(
      (result) => id === request && setBranches(result.branches),
      (reason) => id === request && setError(String(reason)),
    );
    commands.gitWorktreeList(repo, env).then(
      (all) => id === request && setTrees(all),
      () => {},
    );
  }

  const name = () => query().trim().replace(/\s+/g, "-");
  const rows = createMemo<Row[]>(() => {
    const words = query().toLowerCase().split(/\s+/).filter(Boolean);
    const has = (...texts: (string | null | undefined)[]) => {
      const text = texts.join(" ").toLowerCase();
      return words.every((word) => text.includes(word));
    };
    const all = branches() ?? [];
    const local = all.filter(({ kind }) => kind === "local");
    const found: Row[] = local
      .filter((entry) => has(entry.name))
      .sort((a, b) => Number(b.isHead) - Number(a.isHead))
      .map((entry) => ({
        id: `branch ${entry.name}`,
        kind: "branch",
        name: entry.name,
        current: entry.isHead,
      }));
    for (const { name, kind, worktreePath: path } of all)
      if (kind === "worktree" && path && has(name, path))
        found.push({
          id: `tree ${path}`,
          kind: "tree",
          name,
          path,
          main: trees().find((tree) => tree.path === path)?.isMain ?? true,
        });
    const wanted = name();
    if (branches() && wanted && !all.some((entry) => entry.name === wanted))
      for (const kind of ["newBranch", "newTree"] as const)
        if (kind === "newBranch" || props.onOpen)
          found.push({ id: kind, kind, name: wanted });
    return found;
  });
  const at = () => Math.min(index(), rows().length - 1);

  function addTree(name: string, exists: boolean) {
    void props.mutate("Creating worktree…", async (root, env) => {
      const config = await commands.taskProjectConfig(root, env);
      const added = await commands.gitWorktreeAdd(
        root,
        {
          taskSlug: name,
          branch: { mode: exists ? "existingBranch" : "newBranch", name },
          include: config.worktree.include,
        },
        env,
      );
      props.onOpen?.(added.path);
      return `Created worktree ${short(added.branch) ?? name}`;
    });
  }

  function choose(row: Row) {
    if (row.path) props.onOpen?.(row.path);
    else if (row.kind === "newTree") addTree(row.name, false);
    else if (!row.current)
      void props.mutate("Checking out…", async (root, env) => {
        if (row.kind === "newBranch")
          await commands.gitBranchCreate(root, row.name, null, env);
        await commands.gitCheckoutBranch(root, row.name, env);
        return `Checked out ${row.name}`;
      });
  }

  async function remove(path: string) {
    setKept({ path, why: "Removing…" });
    const id = request;
    let why: string;
    try {
      const { repo, env } = props;
      const preview = await commands.gitWorktreeRemovePreview(
        repo,
        path,
        null,
        env,
      );
      if (id !== request || repo !== props.repo || env !== props.env) return;
      const review = preview.review;
      // The quick action removes clean checkouts only. Never accept losses on the user's behalf.
      if (
        !review?.safe ||
        review.outcome !== "preview" ||
        review.losses.length ||
        preview.blockers.length ||
        preview.inconclusive.length ||
        review.state.options.deleteBranch
      ) {
        setKept({ path, why: lossOf(preview) });
        return;
      }
      const report = await commands.gitWorktreeRemove(
        repo,
        path,
        { expected: review.state, accepted: [] },
        env,
      );
      if (id !== request) return;
      if (report.removed) {
        // Its branch stays, and is one that can be checked out again.
        const { branches: left } = await commands.gitListBranches(repo, env);
        if (id === request) {
          setBranches(left);
          setKept(undefined);
        }
        return;
      }
      why = lossOf(report);
    } catch (reason) {
      why = String(reason);
    }
    if (id === request) setKept({ path, why });
  }

  return (
    <Popover
      label="Branches and worktrees"
      class="w-72 gap-0 p-1.5"
      initialFocus="input"
      onOpen={load}
      trigger={({ id, open, toggle }) => (
        <button
          type="button"
          aria-haspopup="dialog"
          aria-expanded={open() ? "true" : "false"}
          aria-controls={open() ? id : undefined}
          aria-label="Switch branch"
          title={props.repo}
          disabled={props.busy}
          class="inline-flex h-7 min-w-0 cursor-pointer items-center gap-1.5 rounded-md px-1.5 text-xs font-medium hover:bg-accent aria-expanded:bg-accent"
          onClick={toggle}
        >
          <Icon
            icon={GitBranchIcon}
            size={14}
            strokeWidth={1.75}
            class="shrink-0 text-muted-foreground"
          />
          <span class="truncate">{props.branch || "Loading"}</span>
          <Icon
            icon={ArrowDown01Icon}
            size={12}
            class="shrink-0 text-muted-foreground"
          />
        </button>
      )}
    >
      {(close) => {
        let list!: HTMLUListElement;
        const pick = (row: Row) => {
          close();
          choose(row);
        };
        return (
          <>
            <input
              type="text"
              aria-label="Find or create a branch"
              placeholder="Find or create a branch"
              autocomplete="off"
              autocapitalize="off"
              spellcheck={false}
              class="w-full min-w-0 bg-transparent px-2 pt-1 pb-2 text-xs outline-none placeholder:text-muted-foreground"
              value={query()}
              onInput={(event) => {
                setQuery(event.currentTarget.value);
                setIndex(0);
              }}
              onKeyDown={(event) => {
                if (event.isComposing || !rows().length) return;
                const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
                if (event.key === "Enter") pick(rows()[at()]);
                else if (step) {
                  const next = (at() + step + rows().length) % rows().length;
                  setIndex(next);
                  list.children[next]?.scrollIntoView?.({ block: "nearest" });
                } else return;
                event.preventDefault();
              }}
            />
            <Show when={error()}>
              <p role="alert" class="px-2 py-1.5 text-xs text-destructive">
                {error()}
              </p>
            </Show>
            <Show when={!branches() && !error()}>
              <span class="px-2 py-1.5 text-muted-foreground">
                <Spinner class="size-3" />
              </span>
            </Show>
            <ul ref={list} class="max-h-80 overflow-x-hidden overflow-y-auto">
              <For each={rows()} keyed={(row) => row.id}>
                {(row, place) => {
                  const why = () =>
                    row().path && kept()?.path === row().path
                      ? kept()?.why
                      : undefined;
                  const making = () => row().kind.startsWith("new");
                  return (
                    <li
                      data-active={place() === at() ? "" : undefined}
                      class="group flex items-center rounded-md pr-1 data-active:bg-foreground/[0.07]"
                      onPointerMove={() => setIndex(place())}
                    >
                      <button
                        type="button"
                        aria-current={row().current ? "true" : undefined}
                        title={row().path ?? row().name}
                        class="flex min-w-0 flex-1 cursor-pointer items-center gap-2 px-2 py-1.5 text-left text-xs outline-none"
                        onFocus={() => setIndex(place())}
                        onClick={() => pick(row())}
                      >
                        <Icon
                          icon={
                            making()
                              ? row().kind === "newTree"
                                ? FolderAddIcon
                                : Add01Icon
                              : row().path
                                ? Folder01Icon
                                : GitBranchIcon
                          }
                          size={14}
                          strokeWidth={1.75}
                          class="shrink-0 text-muted-foreground"
                        />
                        <span class="flex min-w-0 flex-1 flex-col">
                          <span class="truncate">
                            <Show when={making()}>
                              <span class="text-muted-foreground">
                                {row().kind === "newTree"
                                  ? "New worktree "
                                  : "New branch "}
                              </span>
                            </Show>
                            {row().name}
                          </span>
                          <Show when={row().path}>
                            <span
                              role={why() ? "status" : undefined}
                              class={
                                why()
                                  ? "text-[11px] text-amber-600 dark:text-amber-400"
                                  : "truncate text-[11px] text-muted-foreground"
                              }
                            >
                              {why() ?? row().path}
                            </span>
                          </Show>
                        </span>
                        <Show when={row().current}>
                          <Icon icon={Tick02Icon} size={14} strokeWidth={2} />
                        </Show>
                      </button>
                      <Show when={row().path && !row().main}>
                        <RowButton
                          label={`Remove worktree ${row().name}`}
                          icon={Delete02Icon}
                          onClick={() => void remove(row().path as string)}
                        />
                      </Show>
                      <Show
                        when={
                          row().kind === "branch" &&
                          !row().current &&
                          props.onOpen
                        }
                      >
                        <RowButton
                          label={`Open ${row().name} in a new worktree`}
                          icon={FolderAddIcon}
                          onClick={() => {
                            close();
                            addTree(row().name, true);
                          }}
                        />
                      </Show>
                    </li>
                  );
                }}
              </For>
            </ul>
          </>
        );
      }}
    </Popover>
  );
}

function RowButton(props: {
  label: string;
  icon: typeof Delete02Icon;
  onClick(): void;
}) {
  return (
    <button
      type="button"
      aria-label={props.label}
      title={props.label}
      class="flex size-6 shrink-0 cursor-pointer items-center justify-center rounded text-muted-foreground opacity-0 outline-none hover:text-foreground focus-visible:opacity-100 focus-visible:ring-1 focus-visible:ring-ring group-data-active:opacity-100"
      onClick={props.onClick}
    >
      <Icon icon={props.icon} size={14} strokeWidth={1.75} />
    </button>
  );
}
