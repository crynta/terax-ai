import {
  commands,
  type FolderTurns_Serialize,
  type PageScope,
  type TurnsTopic_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { isTauri } from "@tauri-apps/api/core";
import { notifyRepositoryChanged, requestFileRefresh } from "@/core/gitChanges";
import { useTopic } from "@/core/state";
import {
  beginTerminalResizeInteraction,
  endTerminalResizeInteraction,
} from "@/core/terminalResizeInteraction";
import { writeClipboardText } from "@/core/textClipboard";
import { Button } from "@/ui/button";
import { EmptyState } from "@/ui/EmptyState";
import { Icon } from "@/ui/Icon";
import { MenuItem, MenuLabel, MenuSeparator } from "@/ui/menu-items";
import { DropdownMenu } from "@/ui/menu-popup";
import { Spinner } from "@/ui/spinner";
import { toast } from "@/ui/toast";
import {
  ArrowDown01Icon,
  ArrowUp01Icon,
  Cancel01Icon,
  Copy01Icon,
  Delete02Icon,
  Folder01Icon,
  MoreHorizontalIcon,
  ParagraphSpacingIcon,
  RefreshIcon,
  Target02Icon,
  UndoIcon,
  UnfoldLessIcon,
  UnfoldMoreIcon,
  GitCompareIcon,
} from "@hugeicons/core-free-icons";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  Loading,
  lazy,
  onCleanup,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import { sameItem } from "@/features/github/lib/links";
import { createReview, type Pick, type View } from "./createReview";
import {
  asPrompt,
  follow as followComment,
  placeOf,
  quoteOf,
  type ReviewComment,
} from "./lib/comments";
import {
  breakdown,
  byFolder,
  type Folder,
  type Kind,
  kindOf,
  kinds,
  linesOf,
  type ReviewFile,
  startsClosed,
} from "./lib/files";
import { type Following, followNext } from "./lib/follow";
import {
  isViewed,
  keepComments,
  keepSpacing,
  readComments,
  readSpacing,
  readViewed,
  withViewed,
} from "./lib/kept";
import {
  type Draft,
  type Hunk,
  type Patch,
  unfold,
  unfoldable,
} from "./lib/rows";
import {
  clock,
  emptyText,
  latestTurn,
  marksNote,
  problemText,
  refusalText,
  scopeSentence,
  skippedText,
  who,
} from "./lib/words";
import type { ReviewTarget } from "./open";
import { RestoreDialog } from "./RestoreDialog";
import { type ListHandle, ReviewList } from "./ReviewList";
import { Count } from "./ReviewRows";
import "./review.css";

const ItemView = lazy(() => import("@/features/github/ItemView"));

/** An agent someone started in the terminal on screen. */
export type PaneAgent = {
  name: string;
  /** Its question is on screen, so typed text would answer it. */
  asking: boolean;
  /** Puts text into its prompt without sending it. */
  paste(text: string): boolean;
};

type Props = {
  target: ReviewTarget;
  env: WorkspaceEnv | null;
  pane?: PaneAgent;
  shortcut: string;
  /** Gives the keyboard back to what is beside the card. */
  onLeave(): void;
  onClose(): void;
  onOpenFile(path: string, line?: number): void | Promise<void>;
  /** The space beside the card changed. */
  onLayout(): void;
  onError(error: unknown): void;
};

const WIDTH = "terax.review.width";
const MIN = 360;
const MIN_BESIDE = 420;

function savedWidth() {
  const width = Number(localStorage.getItem(WIDTH));
  return width >= MIN ? width : undefined;
}

export default function ReviewCard(props: Props) {
  const [room, setRoom] = createSignal(
    untrack(() => document.documentElement.clientWidth),
  );
  const [wanted, setWanted] = createSignal(savedWidth());
  const [root, setRoot] = createSignal<string>();
  let card!: HTMLElement;
  const gesture = {};
  const item = createMemo(() => props.target.item, { equals: sameItem });

  const narrow = () => room() < MIN + MIN_BESIDE;
  const width = createMemo(() =>
    Math.round(
      Math.min(
        Math.max(MIN, room() - MIN_BESIDE),
        Math.max(MIN, wanted() ?? room() * 0.4),
      ),
    ),
  );
  const keep = (next: number) => {
    setWanted(
      Math.min(Math.max(MIN, next), Math.max(MIN, room() - MIN_BESIDE)),
    );
  };
  const persist = () => {
    try {
      localStorage.setItem(WIDTH, String(untrack(width)));
    } catch {
      /* storage may be unavailable */
    }
  };

  // Terminals in subfolders of one checkout share one review.
  createEffect(
    () => [props.target.folder, props.env] as const,
    ([folder, env]) => {
      let gone = false;
      void commands
        .gitResolveRepo(folder, env)
        .then((repo) => repo?.repoRoot ?? folder)
        .catch(() => folder)
        .then((root) => {
          if (!gone) setRoot(root);
        });
      return () => {
        gone = true;
      };
    },
  );

  onSettled(() => {
    const parent = card.parentElement;
    const observer = new ResizeObserver(
      () => parent && setRoom(parent.clientWidth),
    );
    if (parent) observer.observe(parent);
    return () => {
      observer.disconnect();
      endTerminalResizeInteraction(gesture);
    };
  });
  const taken = createMemo(() => (narrow() ? 0 : width()));
  createEffect(taken, () => {
    props.onLayout();
  });

  let from: { x: number; width: number } | undefined;
  const finish = () => {
    if (!from) return;
    from = undefined;
    persist();
    endTerminalResizeInteraction(gesture);
    props.onLayout();
  };

  return (
    <aside
      ref={card}
      class="rv-card terax-pane"
      data-narrow={narrow() ? "" : undefined}
      style={narrow() ? undefined : { width: `${width()}px` }}
      aria-label="Follow and review"
    >
      <Show when={!narrow()}>
        {/* biome-ignore lint/a11y/useSemanticElements: A focusable splitter has no native element. */}
        <div
          class="rv-divider"
          role="separator"
          tabindex={0}
          aria-label="Resize the review"
          aria-orientation="vertical"
          aria-valuemin={MIN}
          aria-valuemax={Math.max(MIN, room() - MIN_BESIDE)}
          aria-valuenow={width()}
          onPointerDown={(event) => {
            if (event.button !== 0) return;
            event.preventDefault();
            event.currentTarget.setPointerCapture(event.pointerId);
            from = { x: event.clientX, width: width() };
            beginTerminalResizeInteraction(gesture);
          }}
          onPointerMove={(event) => {
            if (from) keep(from.width + from.x - event.clientX);
          }}
          onPointerUp={finish}
          onLostPointerCapture={finish}
          onDblClick={() => {
            setWanted(undefined);
            localStorage.removeItem(WIDTH);
          }}
          onKeyDown={(event) => {
            const by =
              event.key === "ArrowLeft"
                ? 24
                : event.key === "ArrowRight"
                  ? -24
                  : 0;
            if (!by) return;
            event.preventDefault();
            event.stopPropagation();
            keep(width() + by);
            queueMicrotask(persist);
          }}
        />
      </Show>
      <Show when={item()} keyed>
        {(item) => (
          <Loading>
            <ItemView {...props} item={item} narrow={narrow()} />
          </Loading>
        )}
      </Show>
      <Show
        when={!item() && root()}
        keyed
        fallback={
          !item() && (
            <div class="rv-state">
              <Spinner class="size-4 text-muted-foreground" />
            </div>
          )
        }
      >
        {(root) => <Review {...props} root={root} narrow={narrow()} />}
      </Show>
    </aside>
  );
}

/** What each checkout showed last, for as long as the app runs. */
type Memory = {
  pick?: Pick;
  folds: ReadonlyMap<string, boolean>;
  undone?: { id: number; label: string };
};
const memories = new Map<string, Memory>();

const scopes: { kind: PageScope["kind"]; label: string; title: string }[] = [
  { kind: "new", label: "New", title: "What you have not reviewed yet" },
  { kind: "turn", label: "Turn", title: "What one turn of an agent changed" },
  {
    kind: "uncommitted",
    label: "Uncommitted",
    title: "Everything since the last commit",
  },
  { kind: "branch", label: "Branch", title: "Everything on this branch" },
];

/** Where there is something to see when this view is empty. */
function elsewhere({ scope, page }: View) {
  if (scope.kind === "turn" && !page.live && page.turns.turns.length > 1)
    return { kind: "new", label: "Show everything new" } as const;
  if (page.base && scope.kind !== "branch")
    return { kind: "branch", label: "Show this branch" } as const;
}

const plural = (count: number, one: string) =>
  `${count.toLocaleString("en")} ${one}${count === 1 ? "" : "s"}`;
const nameOf = (path: string) => path.slice(path.lastIndexOf("/") + 1);

function Review(props: Props & { root: string; narrow: boolean }) {
  const root = untrack(() => props.root);
  const memory: Memory = memories.get(root) ?? { folds: new Map() };
  const topic = isTauri()
    ? (useTopic("turns") as { value?: TurnsTopic_Serialize })
    : undefined;
  const [pick, setPick] = createSignal<Pick | undefined>(
    untrack(() => (props.target.follow ? undefined : memory.pick)),
  );
  const [following, setFollowing] = createSignal<Following>({
    on: untrack(() => props.target.follow),
    paused: false,
  });
  const [folds, setFolds] = createSignal(memory.folds);
  const [viewed, setViewed] = createSignal(readViewed());
  const [comments, setComments] = createSignal(readComments(root));
  const [undone, setUndone] = createSignal(memory.undone);
  const [restoring, setRestoring] = createSignal<number>();
  const [busy, setBusy] = createSignal(false);
  const [spacing, setSpacing] = createSignal(readSpacing());
  /** Only one kind of file, picked from what the change is made of. */
  const [only, setOnly] = createSignal<Kind>();
  /** A change that waits because someone is looking at another one. */
  const [missed, setMissed] = createSignal<string>();
  let list: ListHandle | undefined;
  let body!: HTMLDivElement;

  createEffect(
    () => ({ pick: pick(), folds: folds(), undone: undone() }),
    (next) => void memories.set(root, next),
  );

  const active = () => following().on && !following().paused;
  const atWork = () => {
    const turns = folder();
    return !!turns && running(turns);
  };
  const running = (turns: FolderTurns_Serialize) =>
    turns.turns.some((turn) => turn.running);
  const review = createReview({
    root: () => props.root,
    env: () => props.env,
    pick,
    turns: () => topic?.value?.folders,
    settle(turns) {
      const kind =
        turns.turns.length && (!following().on || running(turns))
          ? "turn"
          : "new";
      const next = { kind } as const;
      setPick(next);
      return next;
    },
    viewed: (at, file) => isViewed(viewed(), at, file),
    spacing,
  });
  const { view, turn, folder } = review;

  // Someone who reads a turn keeps it when the next one begins.
  createEffect(
    () => [active(), pick(), turn()?.id] as const,
    ([active, pick, id]) => {
      if (pick?.kind !== "turn" || id === undefined) return;
      if (!active && pick.turn === undefined)
        setPick({ kind: "turn", turn: id });
      if (active && pick.turn !== undefined) setPick({ kind: "turn" });
    },
  );
  const newer = createMemo(() => {
    const latest = latestTurn(folder()?.turns ?? []);
    const shown = turn();
    return !active() && shown && latest?.running && latest.id !== shown.id
      ? latest
      : undefined;
  });

  /** Patches with more of the file around their changes than Git gives. */
  const [wider, setWider] = createSignal<
    ReadonlyMap<string, { base: Patch; patch: Patch; ended: boolean }>
  >(new Map());
  const widened = (path: string) => {
    const found = wider().get(path);
    return found && found.base === view()?.patches.get(path)
      ? found
      : undefined;
  };
  const patchOf = (path: string) =>
    widened(path)?.patch ?? view()?.patches.get(path);
  async function showMore(file: ReviewFile, at: number, above?: number) {
    const base = view()?.patches.get(file.path);
    const patch = patchOf(file.path);
    const hunk = patch?.hunks.at(at);
    if (!base || !patch || !hunk) return;
    send("touch");
    const { first, count } = unfoldable(hunk, above);
    try {
      const lines = await commands.reviewLines(root, file.after, first, count);
      if (patchOf(file.path) !== patch) return;
      const side = above === undefined ? "below" : "above";
      setWider((wider) =>
        new Map(wider).set(file.path, {
          base,
          patch: {
            ...patch,
            hunks: patch.hunks.map((other) =>
              other === hunk ? unfold(hunk, side, lines) : other,
            ),
          },
          ended:
            widened(file.path)?.ended ||
            (side === "below" && lines.length < count),
        }),
      );
    } catch (error) {
      props.onError(error);
    }
  }

  const placed = createMemo(() =>
    comments().map((comment) => {
      const patch = patchOf(comment.path);
      return patch ? followComment(comment, patch.hunks) : comment;
    }),
  );
  const change = (next: ReviewComment[]) => {
    setComments(next);
    keepComments(root, next);
  };
  const seen = (file: ReviewFile) => isViewed(viewed(), root, file);
  const starts = createMemo(() => startsClosed(view()?.files ?? [], seen));
  const closed = (file: ReviewFile) => {
    const why = starts().get(file.path);
    const fold = folds().get(file.path);
    return { closed: fold ?? why !== undefined, why };
  };
  const parts = createMemo(() => breakdown(view()?.files ?? []));
  const kind = () => {
    const wanted = only();
    return parts().some((part) => part.kind === wanted) ? wanted : undefined;
  };
  const files = createMemo(() => {
    const wanted = kind();
    const all = view()?.files ?? [];
    return wanted ? all.filter((file) => kindOf(file) === wanted) : all;
  });
  const folders = createMemo(() => byFolder(files()));
  // A folder ends with a slash, so it is never taken for a file.
  const folderKey = (folder: Folder) => `${folder.path}/`;
  const folded = (folder: Folder) => folds().get(folderKey(folder)) ?? false;
  function foldAll(what: { files: boolean; folders: boolean }) {
    setFolds(
      (folds) =>
        new Map([
          ...folds,
          ...files().map((file) => [file.path, what.files] as const),
          ...folders().map((f) => [folderKey(f), what.folders] as const),
        ]),
    );
    if (!what.files) for (const file of files()) void review.load(file);
  }
  const anyOpen = () =>
    folders().some((f) => !folded(f) && f.files.some((x) => !closed(x).closed));
  function fold(file: ReviewFile, closed: boolean) {
    setFolds((folds) => new Map(folds).set(file.path, closed));
    if (!closed) void review.load(file);
  }
  /** Makes a file visible whatever is folded or left out. */
  function reveal(file: ReviewFile) {
    if (kind() && kind() !== kindOf(file)) setOnly(undefined);
    const folder = byFolder(view()?.files ?? []).find((f) =>
      f.files.some(({ path }) => path === file.path),
    );
    if (folder && folded(folder))
      setFolds((folds) => new Map(folds).set(folderKey(folder), false));
    fold(file, false);
  }
  function view1(file: ReviewFile) {
    const on = !seen(file);
    setViewed((viewed) => withViewed(viewed, root, file, on));
    setFolds((folds) => {
      const next = new Map(folds);
      next.delete(file.path);
      return next;
    });
    if (!on) void review.load(file);
  }

  const send = (event: "toggle" | "touch" | "resume") => {
    const next = followNext(following(), event);
    if (next === following()) return;
    setFollowing(next);
    if (!next.on || next.paused) return;
    setMissed(undefined);
    const live = view()?.page.live;
    const turns = folder();
    if (turns && running(turns) && pick()?.kind === "turn")
      setPick({ kind: "turn" });
    else if (!live) setPick({ kind: turns && running(turns) ? "turn" : "new" });
    else {
      const spot = review.change()?.spot;
      if (spot) list?.bring(spot);
    }
  };
  createEffect(review.change, (change) => {
    if (!change?.spot || !following().on) return;
    if (following().paused || list?.held()) setMissed(change.spot.path);
    else {
      setMissed(undefined);
      const { path } = change.spot;
      const file = view()?.files.find((file) => file.path === path);
      if (file && kind() && kind() !== kindOf(file)) setOnly(undefined);
      list?.bring(change.spot);
    }
  });
  const nothing: ReadonlySet<string> = new Set();
  const fresh = () => (following().on && review.change()?.fresh) || nothing;

  function choose(next: Pick) {
    setPick(next);
    if (following().on) setFollowing({ on: false, paused: false });
    list?.focus();
  }

  async function during(work: () => Promise<void>) {
    if (busy()) return;
    setBusy(true);
    try {
      await work();
    } catch (error) {
      props.onError(error);
    } finally {
      setBusy(false);
    }
  }
  function changedOnDisk(paths: readonly string[]) {
    notifyRepositoryChanged(root, props.env);
    requestFileRefresh(root, props.env, paths);
    review.refresh();
  }
  function undoBack(id: number) {
    void during(async () => {
      const outcome = await commands.reviewRestore(
        root,
        { kind: "undo", id },
        null,
      );
      if (outcome.refusal)
        return void toast("Not brought back", {
          description: refusalText(outcome.refusal),
        });
      setUndone(undefined);
      changedOnDisk(outcome.paths);
      toast("Brought back");
    });
  }
  function report(
    outcome: Awaited<ReturnType<typeof commands.reviewUndo>>,
    label: string,
  ) {
    if (outcome.refusal)
      return void toast("Nothing was undone", {
        description: refusalText(outcome.refusal),
      });
    const { undo } = outcome;
    if (undo !== null) setUndone({ id: undo, label });
    changedOnDisk(outcome.paths);
    const left = outcome.skipped[0];
    toast(label, {
      description: left
        ? `${plural(outcome.skipped.length, "file")} stayed as ${outcome.skipped.length === 1 ? "it was" : "they were"}. ${nameOf(left.path)}: ${skippedText(left.reason)}.`
        : outcome.stagedKept
          ? "What was staged is still staged."
          : undefined,
      action:
        undo === null
          ? undefined
          : { label: "Bring back", onClick: () => undoBack(undo) },
    });
  }
  function undo(file: ReviewFile, hunk?: Hunk) {
    const page = view()?.page;
    if (!page) return;
    send("touch");
    void during(async () => {
      const outcome = await commands.reviewUndo(root, {
        from: page.from,
        to: page.to,
        path: file.path,
        oldPath: file.oldPath,
        hunk: hunk?.id ?? null,
      });
      report(
        outcome,
        hunk
          ? `Undid one change in ${nameOf(file.path)}`
          : `Undid ${nameOf(file.path)}`,
      );
    });
  }

  function comment(draft: Draft, text: string) {
    const patch = patchOf(draft.path);
    change([
      ...comments(),
      {
        ...draft,
        id: crypto.randomUUID(),
        quote: quoteOf(patch?.hunks ?? [], draft.side, draft.start, draft.end),
        text,
      },
    ]);
  }
  function editComment(id: string, text: string | null) {
    change(
      comments().flatMap((comment) =>
        comment.id !== id
          ? [comment]
          : text === null
            ? []
            : [{ ...comment, text }],
      ),
    );
  }
  const receiver = () => props.target.agent ?? props.pane;
  async function copy() {
    await writeClipboardText(asPrompt(placed()));
    toast(`${plural(comments().length, "comment")} copied`);
  }
  const keepAgain = (gone: readonly ReviewComment[]) => ({
    label: "Keep comments",
    onClick: () =>
      change([
        ...gone,
        ...comments().filter((c) => !gone.some((g) => g.id === c.id)),
      ]),
  });
  function sendComments() {
    const { agent } = props.target;
    const sent = comments();
    const text = asPrompt(placed());
    const count = plural(sent.length, "comment");
    const bringBack = keepAgain(sent);
    void during(async () => {
      if (agent) {
        const { delivery } = await commands.orchSend(agent.key, text, false);
        if (delivery === "failed")
          return void toast.error(`${agent.name} could not be reached`, {
            description: "Your comments are still here.",
          });
        change([]);
        return void toast(`${count} sent to ${agent.name}`, {
          description:
            delivery === "queued"
              ? "It reads them after this turn."
              : undefined,
          action: bringBack,
        });
      }
      const { pane } = props;
      if (!pane) return copy();
      if (pane.asking)
        return void toast(`${pane.name} waits for an answer`, {
          description: "Answer it first, then send your comments.",
        });
      if (!pane.paste(text))
        return void toast(`${pane.name} cannot take text right now`, {
          description: "Your comments are still here. You can copy them.",
          action: { label: "Copy", onClick: () => void copy() },
        });
      change([]);
      props.onLeave();
      toast(`${count} in ${pane.name}'s prompt`, {
        description: "Press Enter there to send.",
        action: bringBack,
      });
    });
  }

  function markReviewed() {
    const page = view()?.page;
    if (!page) return;
    void during(async () => {
      await commands.reviewMarkReviewed(root, page.to, page.leftOut);
      choose({ kind: "new" });
      review.refresh();
      toast("Marked as reviewed", {
        description: "New now shows only what changes from here.",
      });
    });
  }

  const done = createMemo(() => files().filter(seen).length);
  const shown = () => (review.waiting() ? undefined : view());
  const sentence = createMemo(() => {
    const at = pick();
    if (!at) return "";
    const working = folder()?.working ?? [];
    const shared =
      at.kind !== "turn" && working.length > 1
        ? ` ${new Intl.ListFormat("en").format(working)} work here now, and Terax cannot tell whose change is whose.`
        : "";
    return (
      scopeSentence(
        at.kind === "turn" ? { kind: "turn", id: 0 } : { kind: at.kind },
        shown()?.page,
        turn(),
      ) + shared
    );
  });
  const notes = createMemo(() => {
    const page = shown()?.page;
    const left = page?.leftOut ?? [];
    // Only what someone must know to trust the list. The rest is a tooltip.
    return [
      review.behind() && "This could not be brought up to date.",
      marksNote(folder()),
      page?.truncated && "There are more files than can be shown here.",
      left.length > 0 &&
        `Not shown: ${left
          .slice(0, 3)
          .map(
            ({ path, reason }) =>
              `${path} (${reason === "large" ? "too large" : "could not be read"})`,
          )
          .join(
            ", ",
          )}${left.length > 3 ? ` and ${left.length - 3} more` : ""}.`,
    ].filter((note): note is string => !!note);
  });
  /** Nothing to choose from where there is nothing to compare. */
  const usable = () =>
    !/^(notGit|wsl|noGit)$/.test(review.problem()?.kind ?? "");

  onSettled(() => {
    if (props.target.focus) body.focus({ preventScroll: true });
  });
  onCleanup(() => {
    list = undefined;
  });

  function onKeyDown(event: KeyboardEvent) {
    if (
      event.defaultPrevented ||
      event.metaKey ||
      event.ctrlKey ||
      event.altKey
    )
      return;
    const target = event.target as HTMLElement;
    if (target.closest("textarea, input")) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (props.narrow) props.onClose();
      props.onLeave();
      return;
    }
    if (event.key === "f") {
      event.preventDefault();
      send(following().paused ? "resume" : "toggle");
      return;
    }
    if (event.key === "Enter" && target.closest("button, [role=separator]"))
      return;
    if (!list?.key(event.key)) return;
    event.preventDefault();
    if (event.key !== "o") send("touch");
  }

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: The keys belong to everything inside the card.
    <div
      ref={body}
      class="rv-body"
      tabindex={-1}
      onKeyDown={(event) => onKeyDown(event)}
    >
      <header class="rv-head">
        <Show when={usable()} fallback={<span class="rv-title">Review</span>}>
          <fieldset class="rv-scopes" aria-label="What to show">
            <For each={scopes} keyed={(scope) => scope.kind}>
              {(scope) => (
                <Show
                  when={
                    scope().kind === "turn" && (folder()?.turns.length ?? 0) > 1
                  }
                  fallback={
                    <button
                      type="button"
                      title={
                        (pick()?.kind === scope().kind && sentence()) ||
                        scope().title
                      }
                      aria-pressed={
                        pick()?.kind === scope().kind ? "true" : "false"
                      }
                      onClick={() => choose({ kind: scope().kind })}
                    >
                      {scope().label}
                    </button>
                  }
                >
                  <DropdownMenu
                    label="Turns"
                    class="max-h-80 w-72 overflow-y-auto"
                    trigger={(trigger) => (
                      <button
                        id={trigger.triggerId}
                        type="button"
                        title={
                          (pick()?.kind === scope().kind && sentence()) ||
                          scope().title
                        }
                        aria-pressed={
                          pick()?.kind === "turn" ? "true" : "false"
                        }
                        aria-haspopup="menu"
                        aria-expanded={trigger.open() ? "true" : "false"}
                        aria-controls={trigger.open() ? trigger.id : undefined}
                        onClick={trigger.toggle}
                        onKeyDown={trigger.onKeyDown}
                      >
                        Turn
                        <Icon
                          icon={ArrowDown01Icon}
                          size={10}
                          strokeWidth={2}
                        />
                      </button>
                    )}
                  >
                    {() => (
                      <For
                        each={[...(folder()?.turns ?? [])].reverse()}
                        keyed={(turn) => turn.id}
                      >
                        {(item) => (
                          <MenuItem
                            kind="radio"
                            label={`${who(item())} ${clock(item().startedAt)}`}
                            checked={
                              pick()?.kind === "turn" &&
                              turn()?.id === item().id
                            }
                            onSelect={() =>
                              choose({ kind: "turn", turn: item().id })
                            }
                          >
                            <span class="flex min-w-0 flex-1 flex-col">
                              <span class="truncate">{who(item())}</span>
                              <span class="text-xs font-normal text-muted-foreground">
                                {item().running
                                  ? `Working since ${clock(item().startedAt)}`
                                  : `${clock(item().startedAt)}, ${plural(item().files, "file")}`}
                              </span>
                            </span>
                          </MenuItem>
                        )}
                      </For>
                    )}
                  </DropdownMenu>
                </Show>
              )}
            </For>
          </fieldset>
        </Show>
        <Show when={usable() && (atWork() || following().on)}>
          <button
            type="button"
            class="rv-follow"
            aria-label="Follow"
            aria-pressed={active() ? "true" : "false"}
            title="Jump to each change as the agent makes it (f)"
            onClick={() => send(following().paused ? "resume" : "toggle")}
          >
            <Icon icon={Target02Icon} size={14} strokeWidth={1.75} />
            <span>{following().paused ? "Paused" : "Follow"}</span>
          </button>
        </Show>
        <Show when={files().length}>
          <Button
            size="icon-xs"
            variant="ghost"
            aria-label={anyOpen() ? "Collapse all" : "Expand all"}
            title={anyOpen() ? "Collapse all" : "Expand all"}
            onClick={() => foldAll({ files: anyOpen(), folders: false })}
          >
            <Icon
              icon={anyOpen() ? UnfoldLessIcon : UnfoldMoreIcon}
              strokeWidth={1.75}
            />
          </Button>
        </Show>
        <DropdownMenu
          label="Review actions"
          align="end"
          class="w-64"
          trigger={(trigger) => (
            <Button
              id={trigger.triggerId}
              size="icon-xs"
              variant="ghost"
              aria-label="More"
              title="More"
              aria-haspopup="menu"
              aria-expanded={trigger.open() ? "true" : "false"}
              aria-controls={trigger.open() ? trigger.id : undefined}
              onClick={trigger.toggle}
              onKeyDown={trigger.onKeyDown}
            >
              <Icon icon={MoreHorizontalIcon} strokeWidth={1.75} />
            </Button>
          )}
        >
          {() => (
            <>
              <MenuItem
                kind="checkbox"
                checked={!spacing()}
                onSelect={() => {
                  keepSpacing(!spacing());
                  setSpacing((on) => !on);
                }}
              >
                <Icon icon={ParagraphSpacingIcon} strokeWidth={1.75} />
                Hide spacing changes
              </MenuItem>
              <MenuItem
                disabled={!files().length}
                onSelect={() => foldAll({ files: true, folders: true })}
              >
                <Icon icon={Folder01Icon} strokeWidth={1.75} />
                Collapse to folders
              </MenuItem>
              <MenuItem onSelect={() => review.refresh()}>
                <Icon icon={RefreshIcon} strokeWidth={1.75} />
                Refresh
              </MenuItem>
              <Show when={undone()}>
                {(last) => (
                  <MenuItem onSelect={() => undoBack(last().id)}>
                    <Icon icon={UndoIcon} strokeWidth={1.75} />
                    Bring back what was undone
                  </MenuItem>
                )}
              </Show>
              <MenuSeparator />
              <MenuLabel class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 py-2">
                <Keys keys="j k" does="Next, previous change" />
                <Keys keys="[ ]" does="Previous, next file" />
                <Keys keys="v" does="Viewed" />
                <Keys keys="c" does="Comment" />
                <Keys keys="o" does="Open in editor" />
                <Keys keys="f" does="Follow" />
                <Keys keys="Esc" does="Back to the terminal" />
              </MenuLabel>
            </>
          )}
        </DropdownMenu>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label="Close the review"
          title={`Close (${props.shortcut})`}
          onClick={() => {
            props.onClose();
            props.onLeave();
          }}
        >
          <Icon icon={Cancel01Icon} strokeWidth={1.75} />
        </Button>
      </header>
      <Show when={shown() && !review.problem() && parts().length > 1}>
        <fieldset class="rv-parts fade-x" aria-label="What changed">
          <For each={parts()} keyed={(part) => part.kind}>
            {(part) => (
              <button
                type="button"
                aria-pressed={kind() === part().kind ? "true" : "false"}
                title={
                  kind() === part().kind
                    ? "Show everything"
                    : `Show only ${kinds[part().kind].toLowerCase()}, ${plural(part().files, "file")}`
                }
                onClick={() =>
                  setOnly(kind() === part().kind ? undefined : part().kind)
                }
              >
                {kinds[part().kind]}
                <Show
                  when={part().added + part().removed}
                  fallback={<span class="rv-why">{part().files}</span>}
                >
                  <Count added={part().added} removed={part().removed} />
                </Show>
              </button>
            )}
          </For>
        </fieldset>
      </Show>
      <Show when={usable() && notes().length}>
        <div class="rv-notes">
          <For each={notes()}>{(note) => <p>{note}</p>}</For>
        </div>
      </Show>
      <div class="rv-main">
        <Show
          when={!review.problem()}
          fallback={
            <Show when={review.problem()}>
              {(problem) => {
                const text = () => problemText(problem());
                return (
                  <EmptyState icon={GitCompareIcon} {...text()}>
                    <Show when={text().retry}>
                      <Button
                        size="xs"
                        variant="secondary"
                        onClick={() => review.refresh()}
                      >
                        Try again
                      </Button>
                    </Show>
                  </EmptyState>
                );
              }}
            </Show>
          }
        >
          <Show
            when={shown()}
            fallback={
              <div class="rv-state">
                <Spinner class="rv-late size-4 text-muted-foreground" />
              </div>
            }
          >
            {(view) => (
              <Show
                when={view().files.length}
                fallback={
                  <EmptyState
                    icon={GitCompareIcon}
                    {...emptyText(
                      view().scope,
                      view().page,
                      folder()?.turns.length ?? 0,
                    )}
                  >
                    <Show when={elsewhere(view())}>
                      {(next) => (
                        <Button
                          size="xs"
                          variant="secondary"
                          onClick={() => choose({ kind: next().kind })}
                        >
                          {next().label}
                        </Button>
                      )}
                    </Show>
                  </EmptyState>
                }
              >
                <ReviewList
                  view={view()}
                  folders={folders()}
                  folded={folded}
                  patch={(file) => patchOf(file.path)}
                  ended={(file) => !!widened(file.path)?.ended}
                  fresh={fresh()}
                  comments={placed()}
                  viewed={seen}
                  closed={closed}
                  canUndo={(file) => !file.submodule && !file.conflict}
                  handle={(handle) => {
                    list = handle;
                    // It takes over the keyboard once it is there.
                    if (document.activeElement === body) handle.focus();
                  }}
                  onTouch={() => send("touch")}
                  onLeave={() => {
                    const spot = review.change()?.spot;
                    if (!active() || !missed() || !spot || list?.held()) return;
                    setMissed(undefined);
                    list?.bring(spot);
                  }}
                  onFold={fold}
                  onFoldFolder={(folder, closed) =>
                    setFolds((folds) =>
                      new Map(folds).set(folderKey(folder), closed),
                    )
                  }
                  onUnfold={(file, at, above) => void showMore(file, at, above)}
                  onViewed={view1}
                  onOpen={(file, line) =>
                    void Promise.resolve(
                      props.onOpenFile(
                        `${root.replace(/[\\/]$/, "")}/${file.path}`,
                        line,
                      ),
                    ).catch(props.onError)
                  }
                  onUndo={undo}
                  onComment={comment}
                  onEditComment={editComment}
                />
              </Show>
            )}
          </Show>
        </Show>
        <Show
          when={newer() || (following().on && (following().paused || missed()))}
        >
          <button
            type="button"
            class="rv-resume"
            onClick={() => {
              if (newer()) setPick({ kind: "turn" });
              send("resume");
              const spot = review.change()?.spot;
              if (spot) list?.bring(spot);
              setMissed(undefined);
            }}
          >
            <Icon icon={Target02Icon} size={13} strokeWidth={1.75} />
            <span>
              {missed()
                ? `New change in ${nameOf(missed() ?? "")}`
                : newer()
                  ? "A new turn began"
                  : "Follow is paused"}
            </span>
            <b>{newer() ? "Follow" : missed() ? "Show" : "Resume"}</b>
          </button>
        </Show>
      </div>
      <Show when={comments().length}>
        <div class="rv-tray">
          <DropdownMenu
            label="Comments"
            side="top"
            class="max-h-80 w-72 overflow-y-auto"
            trigger={(trigger) => (
              <button
                id={trigger.triggerId}
                type="button"
                class="rv-comments"
                aria-haspopup="menu"
                aria-expanded={trigger.open() ? "true" : "false"}
                aria-controls={trigger.open() ? trigger.id : undefined}
                onClick={trigger.toggle}
                onKeyDown={trigger.onKeyDown}
              >
                {plural(comments().length, "comment")}
                <Icon icon={ArrowUp01Icon} size={11} strokeWidth={2} />
              </button>
            )}
          >
            {() => (
              <>
                <For each={placed()} keyed={(comment) => comment.id}>
                  {(comment) => {
                    const file = () =>
                      view()?.files.some((f) => f.path === comment().path);
                    return (
                      <MenuItem
                        label={comment().text}
                        onSelect={() => {
                          const at = view()?.files.find(
                            (f) => f.path === comment().path,
                          );
                          if (!at)
                            return void toast("Not in this view", {
                              description: `${comment().path} has no changes here.`,
                            });
                          send("touch");
                          reveal(at);
                          requestAnimationFrame(() =>
                            list?.bringComment(comment().id),
                          );
                        }}
                      >
                        <span class="flex min-w-0 flex-1 flex-col">
                          <span class="truncate">{comment().text}</span>
                          <span class="truncate text-xs font-normal text-muted-foreground">
                            {nameOf(comment().path)},{" "}
                            {file() ? placeOf(comment()) : "not in this view"}
                          </span>
                        </span>
                      </MenuItem>
                    );
                  }}
                </For>
                <MenuSeparator />
                <Show when={receiver()}>
                  <MenuItem onSelect={() => void copy()}>
                    <Icon icon={Copy01Icon} strokeWidth={1.75} />
                    Copy as prompt
                  </MenuItem>
                </Show>
                <MenuItem
                  destructive
                  onSelect={() => {
                    const { length } = comments();
                    const action = keepAgain(comments());
                    change([]);
                    toast(`${plural(length, "comment")} removed`, { action });
                  }}
                >
                  <Icon icon={Delete02Icon} strokeWidth={1.75} />
                  Remove all comments
                </MenuItem>
              </>
            )}
          </DropdownMenu>
          <Button size="xs" disabled={busy()} onClick={sendComments}>
            <Show when={receiver()} fallback="Copy as prompt">
              {(to) => (
                <span class="max-w-40 truncate">
                  {props.target.agent
                    ? `Send to ${to().name}`
                    : `Put in ${to().name}'s prompt`}
                </span>
              )}
            </Show>
          </Button>
        </div>
      </Show>
      <Show when={shown() && files().length && !review.problem()}>
        <footer class="rv-foot">
          <span>
            {done()
              ? `${done()} of ${files().length} viewed`
              : plural(files().length, "file")}
            <Count {...linesOf(files())} />
          </span>
          <Show
            when={pick()?.kind !== "turn" && !kind()}
            fallback={
              <Show
                when={!kind()}
                fallback={
                  <Button
                    size="xs"
                    variant="ghost"
                    onClick={() => setOnly(undefined)}
                  >
                    Show all
                  </Button>
                }
              >
                <Button
                  size="xs"
                  variant="ghost"
                  disabled={busy()}
                  onClick={() => setRestoring(turn()?.id)}
                >
                  Go back to before this turn…
                </Button>
              </Show>
            }
          >
            <Button
              size="xs"
              variant="secondary"
              disabled={busy()}
              title="New starts again from here"
              onClick={markReviewed}
            >
              Mark reviewed
            </Button>
          </Show>
        </footer>
      </Show>
      <Show when={restoring()} keyed>
        {(id) => (
          <RestoreDialog
            root={root}
            turn={folder()?.turns.find((turn) => turn.id === id)}
            id={id}
            onDismiss={() => setRestoring(undefined)}
            onDone={(outcome) => {
              setRestoring(undefined);
              report(outcome, "Went back to before this turn");
            }}
          />
        )}
      </Show>
    </div>
  );
}

function Keys(props: { keys: string; does: string }) {
  return (
    <>
      <kbd class="font-mono text-[11px] text-foreground">{props.keys}</kbd>
      <span>{props.does}</span>
    </>
  );
}
