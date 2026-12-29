import {
  commands,
  type FolderTurns_Serialize,
  type ReviewPage_Serialize,
  type PageProblem,
  type PageScope,
  type WorkspaceEnv,
} from "@/core/commands";
import { listen } from "@tauri-apps/api/event";
import {
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  untrack,
} from "solid-js";
import { fileKey, inBatches, inReadingOrder, startsClosed } from "./lib/files";
import { newest, type Spot } from "./lib/follow";
import type { ReviewFile } from "./lib/files";
import type { Patch } from "./lib/rows";
import { latestTurn } from "./lib/words";

/** Between two reads while an agent writes. Long enough to read one change. */
const REST_MS = 600;
const RETRY_MS = [500, 1_500, 4_000];

export type Pick = { kind: PageScope["kind"]; turn?: number };

export type View = {
  /** Which folder and scope this shows. */
  key: string;
  scope: PageScope;
  page: ReviewPage_Serialize;
  files: ReviewFile[];
  patches: ReadonlyMap<string, Patch>;
  /** Changes in spacing are in the patches. */
  spacing: boolean;
};

type Change = { spot?: Spot; fresh: ReadonlySet<string>; at: number };

const asProblem = (error: unknown): PageProblem =>
  error && typeof error === "object" && "kind" in error
    ? (error as PageProblem)
    : { kind: "failed", message: String(error) };

/** Reads one folder and keeps it current for as long as the card is open. */
export function createReview(options: {
  /** The top of the checkout. */
  root(): string;
  env(): WorkspaceEnv | null;
  /** Nothing yet: `settle` is asked once the turns of the folder are known. */
  pick(): Pick | undefined;
  settle(turns: FolderTurns_Serialize): Pick;
  turns(): Record<string, FolderTurns_Serialize> | undefined;
  viewed(root: string, file: ReviewFile): boolean;
  /** Whether changes in spacing count. */
  spacing(): boolean;
}) {
  const [view, setView] = createSignal<View>();
  const [problem, setProblem] = createSignal<PageProblem>();
  const [behind, setBehind] = createSignal(false);
  const [change, setChange] = createSignal<Change>();
  const [read, setRead] = createSignal<{
    root: string;
    turns: FolderTurns_Serialize;
  }>();

  const folder = createMemo(() => {
    const at = options.root();
    const known = read();
    return (
      options.turns()?.[at] ?? (known?.root === at ? known.turns : undefined)
    );
  });
  const turn = createMemo(() => {
    const { kind, turn } = options.pick() ?? {};
    if (kind !== "turn") return;
    const turns = folder()?.turns ?? [];
    return turn === undefined
      ? latestTurn(turns)
      : turns.find((t) => t.id === turn);
  });
  const scope = createMemo<PageScope | undefined>(
    () => {
      const { kind, turn: picked } = options.pick() ?? {};
      if (kind !== "turn") return { kind: kind ?? "latest" };
      const id = picked ?? turn()?.id;
      return id === undefined ? undefined : { kind, id };
    },
    { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) },
  );

  let generation = 0;
  /** The view being read now. */
  let reading: string | undefined;
  let again = false;
  let failures = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let lastRead = 0;
  /** Files opened by hand that did not load with the rest. */
  const wanted = new Set<string>();

  const viewKey = (at: string, scope: PageScope | undefined) =>
    `${at}\0${JSON.stringify(scope)}`;

  async function readPatches(
    page: ReviewPage_Serialize,
    files: ReviewFile[],
    spacing: boolean,
  ) {
    if (!files.length) return [];
    return commands.reviewFiles(
      page.root,
      page.from,
      page.to,
      files.map(({ path, oldPath }) => ({ path, oldPath })),
      spacing,
    );
  }

  const readable = (file: ReviewFile) => !file.binary && !file.submodule;

  async function readPage() {
    const mine = generation;
    const stale = () => mine !== generation;
    const at = options.root();
    const env = options.env();
    const spacing = options.spacing();
    let asked: PageScope = scope() ?? { kind: "latest" };
    reading = viewKey(at, asked);
    const page = await commands.reviewPage(at, asked, env);
    if (stale()) return;
    setRead({ root: at, turns: page.turns });
    if (!options.pick()) {
      if (options.settle(page.turns).kind !== page.scope.kind) return;
      asked = page.scope;
      reading = viewKey(at, asked);
    } else if (!scope()) {
      // Turns were asked for and there are none.
      setProblem(undefined);
      setView({
        key: viewKey(at, undefined),
        scope: { kind: "turn", id: 0 },
        page: { ...page, files: [], leftOut: [] },
        files: [],
        patches: new Map(),
        spacing,
      });
      return;
    }
    const files = inReadingOrder(page.files);
    const key = viewKey(at, asked);
    const shown = untrack(view);
    const before =
      shown?.key === key && shown.spacing === spacing ? shown : undefined;
    const same = new Map(before?.files.map((f) => [f.path, fileKey(f)]));
    const patches = new Map<string, Patch>();
    for (const file of files) {
      const patch = before?.patches.get(file.path);
      if (patch && same.get(file.path) === fileKey(file))
        patches.set(file.path, patch);
    }
    const closed = startsClosed(files, (f) => options.viewed(page.root, f));
    const missing = files.filter(
      (f) =>
        readable(f) &&
        !patches.has(f.path) &&
        (!closed.has(f.path) || wanted.has(f.path)),
    );
    const [first = [], ...rest] = inBatches(missing);
    // Contents and list change together, so nothing on screen goes blank.
    for (const patch of await readPatches(page, first, spacing))
      patches.set(patch.path, patch);
    if (stale()) return;
    const next: View = {
      key,
      scope: asked,
      page,
      files,
      patches,
      spacing,
    };
    setProblem(undefined);
    setView(next);
    if (before && before.page.to !== page.to) {
      const { spot, fresh } = newest(
        files,
        (path) => patches.get(path),
        (path) => before.patches.get(path),
      );
      if (fresh.size) setChange({ spot, fresh, at: Date.now() });
    } else if (!before) setChange(undefined);
    let current = next;
    for (const batch of rest) {
      const found = await readPatches(page, batch, spacing);
      if (stale() || untrack(view) !== current) return;
      const more = new Map(current.patches);
      for (const patch of found) more.set(patch.path, patch);
      current = { ...current, patches: more };
      setView(current);
    }
  }

  async function run() {
    if (reading !== undefined) {
      again = true;
      return;
    }
    clearTimeout(timer);
    timer = undefined;
    reading = "";
    const mine = generation;
    try {
      await readPage();
      if (mine === generation) {
        failures = 0;
        setBehind(false);
      }
    } catch (error) {
      if (mine === generation) failed(asProblem(error));
    } finally {
      reading = undefined;
      lastRead = Date.now();
      if (again || mine !== generation) {
        again = false;
        schedule(mine !== generation ? 0 : REST_MS);
      }
    }
  }

  /** Files change while they are read. The last good view stays meanwhile. */
  function failed(reason: PageProblem) {
    const delay = RETRY_MS[failures];
    const shown = untrack(view)?.key === viewKey(options.root(), scope());
    const passing =
      reason.kind === "failed" || (shown && reason.kind === "gaveUp");
    if (passing && delay !== undefined && (shown || failures === 0)) {
      failures += 1;
      schedule(delay);
      return;
    }
    if (shown && passing) setBehind(true);
    else {
      setView(undefined);
      setProblem(reason);
    }
  }

  function schedule(delay: number) {
    if (timer !== undefined) return;
    timer = setTimeout(
      () => {
        timer = undefined;
        void run();
      },
      Math.max(delay, 0),
    );
  }

  const refresh = () => {
    failures = 0;
    void run();
  };

  /** Reads a file that started closed, once someone opens it. */
  async function load(file: ReviewFile) {
    wanted.add(file.path);
    const at = untrack(view);
    if (!at || at.patches.has(file.path) || !readable(file)) return;
    try {
      const [patch] = await readPatches(at.page, [file], at.spacing);
      const now = untrack(view);
      if (
        !patch ||
        now?.page.to !== at.page.to ||
        now.key !== at.key ||
        now.spacing !== at.spacing
      )
        return;
      setView({ ...now, patches: new Map(now.patches).set(file.path, patch) });
    } catch {
      refresh();
    }
  }

  let lastEnv: WorkspaceEnv | null | undefined;
  let lastSpacing: boolean | undefined;
  createEffect(
    () => [options.root(), options.env(), scope(), options.spacing()] as const,
    ([root, env, scope, spacing]) => {
      // The first read chooses what to show, and has it already.
      const same = env === lastEnv && spacing === lastSpacing;
      lastSpacing = spacing;
      if (same && reading === viewKey(root, scope)) return;
      lastEnv = env;
      generation += 1;
      failures = 0;
      wanted.clear();
      setBehind(false);
      void run();
    },
  );

  // Turns are written after their last change, so a turn that ends is read once more.
  const ended = createMemo(() => {
    const current = turn();
    return current && !current.running ? current.id : undefined;
  });
  let ran: number | undefined;
  createEffect(
    () => [ended(), turn()?.id] as const,
    ([ended, id]) => {
      if (ended !== undefined && ended === ran) schedule(0);
      ran = ended === undefined ? id : undefined;
    },
  );

  createEffect(
    () => [options.root(), options.env()] as const,
    ([at, env]) => {
      let watched: string | undefined;
      let off: (() => void) | undefined;
      let over = false;
      void (async () => {
        const stop = await listen<{ repo: string; kinds: string[] }>(
          "terax:git-changed",
          ({ payload }) => {
            if (
              payload.repo === watched &&
              payload.kinds.some((kind) => kind !== "refs")
            )
              schedule(REST_MS - (Date.now() - lastRead));
          },
        );
        if (over) return stop();
        off = stop;
        const watch = await commands.gitWatch(at, env);
        if (over) return void commands.gitUnwatch(watch.repo);
        watched = watch.repo;
        if (!watch.watching) setBehind(true);
        // Something may have changed before the watch began.
        schedule(REST_MS);
      })().catch(() => setBehind(true));
      return () => {
        over = true;
        off?.();
        if (watched) void commands.gitUnwatch(watched).catch(() => {});
      };
    },
  );

  onCleanup(() => {
    generation += 1;
    clearTimeout(timer);
  });

  /** Nothing to show for the current choice yet. */
  const waiting = createMemo(
    () => !problem() && view()?.key !== viewKey(options.root(), scope()),
  );

  return {
    view,
    problem,
    behind,
    change,
    folder,
    turn,
    scope,
    waiting,
    refresh,
    load,
  };
}
