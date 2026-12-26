import { type Attention_Serialize, commands } from "@/core/commands";
import { IS_MAC } from "@/core/platform";
import { useTopic } from "@/core/state";
import { ScmTooltip } from "@/features/source-control/ScmTooltip";
import { EmptyState } from "@/ui/EmptyState";
import { Icon } from "@/ui/Icon";
import { Button } from "@/ui/button";
import {
  ArrowUpRight01Icon,
  Cancel01Icon,
  Notification01Icon,
  NotificationOff01Icon,
  Tick02Icon,
} from "@hugeicons/core-free-icons";
import {
  type ComponentProps,
  createEffect,
  createMemo,
  createSignal,
  type Element as View,
  For,
  onCleanup,
  Show,
} from "solid-js";
import { AgentCard, GUARD_MS } from "./AgentCard";
import { reason } from "./AgentMessage";
import { AnswerText } from "./AnswerText";
import { TrustHelp } from "./TrustHelp";
import { elapsed, paneOf, type Prompts, type Sources } from "./lib/agentList";
import {
  type Busy,
  type Digest,
  digest,
  type Entry,
  hold,
} from "./lib/attention";
import { foundSessions } from "./lib/foundSessions";
import "./agents.css";

const REST_MS = 4000;
const UNDO_MS = 10_000;
const FRESH = 6;
const BUSY = 5;
const DAY_MS = 864e5;

const clock = new Intl.DateTimeFormat(undefined, {
  hour: "numeric",
  minute: "2-digit",
});
const day = new Intl.DateTimeFormat(undefined, {
  day: "numeric",
  month: "short",
});

// Outlives the card, so a skip can be taken back after a second look.
const [undo, setUndo] = createSignal<{ text: string; run(): unknown }>();
let undoTimer: ReturnType<typeof setTimeout> | undefined;
function offer(text: string, run: () => unknown) {
  clearTimeout(undoTimer);
  setUndo({ text, run });
  undoTimer = setTimeout(() => setUndo(undefined), UNDO_MS);
}
function takeBack() {
  const last = undo();
  clearTimeout(undoTimer);
  setUndo(undefined);
  last?.run();
}

const closed = {
  folderGone: "This session’s folder no longer exists.",
  inUseElsewhere: "This session is in use elsewhere.",
};

function Act(props: {
  label: string;
  keys: string;
  icon: ComponentProps<typeof Icon>["icon"];
  onClick(): void;
}) {
  return (
    <ScmTooltip
      label={`${props.label} (${props.keys})`}
      side="top"
      size="icon-xs"
      variant="ghost"
      class="size-6 text-muted-foreground hover:text-foreground"
      aria-label={props.label}
      tabindex={-1}
      onClick={props.onClick}
    >
      <Icon icon={props.icon} size={13} strokeWidth={2} />
    </ScmTooltip>
  );
}

/** What needs the person, what is new and what still works, from the engine's own list. */
export function ForYou(props: {
  sources: Sources;
  renderIcon(agent: string): View;
  /** Goes to the pane and shows its newest output. */
  onLand(tabId: number, leafId: number): Promise<unknown>;
  onOpenTab(tabId: number): void;
  onOpenFolder?(cwd: string): void;
  /** Sessions outside Terax have been looked through. */
  scanned?: boolean;
  onOpened?(): void;
}) {
  const attention = useTopic("attention") as { value?: Attention_Serialize };
  const prompts = useTopic("orchestration:prompts") as { value?: Prompts };
  const [now, setNow] = createSignal(Date.now());
  const timer = setInterval(() => setNow(Date.now()), 1e4);
  onCleanup(() => clearInterval(timer));

  let root!: HTMLElement;
  let rest: ReturnType<typeof setTimeout> | undefined;
  const [pointing, setPointing] = createSignal(false);
  // A pointer that only rests here must not hold the list back for long.
  const point = (on: boolean) => {
    clearTimeout(rest);
    setPointing(on);
    if (on) rest = setTimeout(() => setPointing(false), REST_MS);
  };
  onCleanup(() => clearTimeout(rest));
  // What is taken back returns at once, also under the pointer.
  let freeUntil = 0;
  const back = () => {
    freeUntil = performance.now() + 1000;
    takeBack();
  };

  const latest = createMemo(() =>
    digest(attention.value, props.sources, prompts.value ?? {}),
  );
  const list = createMemo<Digest>((previous) =>
    previous && pointing() && performance.now() >= freeUntil
      ? hold(previous, latest())
      : latest(),
  );
  const entries = () => [...list().needs, ...list().fresh, ...list().unchecked];
  const [movedAt, setMovedAt] = createSignal(0);
  createEffect(
    () =>
      entries()
        .map(({ subject }) => subject)
        .join(),
    () => void setMovedAt(performance.now()),
  );
  const settled = () => performance.now() - movedAt() > GUARD_MS;

  // Who waits outside Terax is only known while somebody looks.
  void foundSessions.watch(true).catch(() => {});
  onCleanup(() => void foundSessions.watch(false).catch(() => {}));

  const [all, setAll] = createSignal(false);
  const shown = () => (all() ? list().fresh : list().fresh.slice(0, FRESH));
  const [notes, setNotes] = createSignal<Readonly<Record<string, string>>>({});
  const [results, setResults] = createSignal<Readonly<Record<string, string>>>(
    {},
  );
  const timers = new Set<ReturnType<typeof setTimeout>>();
  onCleanup(() => timers.forEach(clearTimeout));
  const say = (subject: string, text: string) => {
    setNotes((current) => ({ ...current, [subject]: text }));
    const timer = setTimeout(() => {
      timers.delete(timer);
      setNotes(({ [subject]: _, ...rest }) => rest);
    }, 5000);
    timers.add(timer);
  };

  const stops = () => [...root.querySelectorAll<HTMLElement>("[data-line]")];
  let skipping: Promise<unknown> | undefined;
  /** The keyboard stays in the list when its line goes away. */
  const passFocus = () => {
    let element: HTMLElement | undefined;
    onCleanup(() => {
      if (!element?.contains(document.activeElement)) return;
      const at = stops().findIndex((stop) => element?.contains(stop));
      // The final line may disappear before the skip command returns its undo token.
      void Promise.resolve(skipping).then(() => {
        if (document.activeElement !== document.body) return;
        const left = stops();
        const next =
          left[at] ??
          left.at(-1) ??
          root.querySelector<HTMLElement>(".for-undo button");
        if (root.isConnected && next) next.focus({ preventScroll: true });
        else root.focus({ preventScroll: true });
      });
    });
    return (value: HTMLElement) => {
      element = value;
    };
  };

  /** Goes to the session, and says why when it is not there any more. */
  async function go(subject: string, key?: string, pane?: Entry["line"]) {
    const { sources } = props;
    const target = pane?.target;
    let at = key ? paneOf(key, sources) : undefined;
    if (target?.kind === "pane") {
      const terminal = sources.terminals[target.ptyId];
      if (
        !terminal?.session ||
        terminal.tabId !== target.tabId ||
        terminal.leafId !== target.leafId
      ) {
        say(subject, "This session has moved or ended.");
        return false;
      }
      at = target;
    }
    try {
      if (at) await props.onLand(at.tabId, at.leafId);
      else if (key && sources.agents[key]) {
        const { tabId } = await commands.orchOpenTerminal(key);
        props.onOpenTab(tabId);
      } else {
        const own = key ? sources.found?.[key] : undefined;
        if (!own || own.action === "none") {
          say(
            subject,
            closed[own?.unavailable as keyof typeof closed] ??
              "This session is not open any more.",
          );
          return false;
        }
        await foundSessions.open(own.key);
      }
    } catch (error) {
      const result = key && sources.agents[key]?.lastResult?.preview;
      const { code } = error as { code?: string };
      say(
        subject,
        reason(code === "agent_unavailable" ? { code: "noTerminal" } : error),
      );
      if (result) setResults((current) => ({ ...current, [subject]: result }));
      return false;
    }
    props.onOpened?.();
    return true;
  }
  let going = false;
  const open = async ({ subject, key, line, item }: Entry) => {
    const help = item?.trustRequired && item.result;
    if (help) {
      setResults((current) => ({ ...current, [subject]: help }));
      return;
    }
    if (entryConsent(line)) return;
    if (going) return;
    going = true;
    const arrived = await go(subject, key, line);
    going = false;
    if (arrived && line.group === "new")
      await commands.attentionSeen(line.id, line.version).catch(console.error);
  };

  const entryConsent = (line: Entry["line"]) =>
    line.target.kind === "backgroundConsent";
  const [deciding, setDeciding] = createSignal<string>();
  const decide = async (entry: Entry, allow: boolean) => {
    const target = entry.line.target;
    if (target.kind !== "backgroundConsent" || deciding() || !settled()) return;
    setDeciding(target.request);
    try {
      await commands.backgroundDecide(target.request, allow);
    } catch {
      say(entry.subject, "This request ended or changed. Look again.");
    } finally {
      setDeciding(undefined);
    }
  };

  const skip = (entry?: Entry) => {
    const { seq, lines } = attention.value ?? {};
    if (seq === undefined) return;
    if (entry && entry.line.group !== "new")
      return say(
        entry.subject,
        entry.blocked
          ? "This stays until it is answered."
          : "This stays until you open or dismiss it.",
      );
    const count = entry
      ? 1
      : (lines ?? []).filter(({ group }) => group === "new").length;
    skipping = commands
      .attentionSkip(
        entry ? { kind: "line", id: entry.line.id } : { kind: "all" },
        seq,
      )
      .then((token) => {
        if (token !== null)
          offer(count > 1 ? `Skipped ${count}.` : "Skipped.", () =>
            commands.attentionUndo(token).catch(console.error),
          );
      })
      .catch(console.error);
  };
  const dismiss = (entry: Entry) => {
    if (entry.line.group === "new") return skip(entry);
    if (entry.blocked)
      return say(entry.subject, "This stays until it is answered.");
    void commands
      .attentionDismiss(entry.line.id)
      .catch(() => say(entry.subject, "This has just changed. Look again."));
  };
  const mute = ({ subject, line, mutable }: Entry) => {
    if (!mutable) return;
    const set = (muted: boolean) =>
      commands.attentionMute(subject, muted).catch(console.error);
    void set(!line.muted);
    offer(
      line.muted
        ? "It may leave you messages again."
        : "It can no longer leave you messages.",
      () => set(line.muted),
    );
  };

  const onKeyDown = (event: KeyboardEvent) => {
    const target = event.target as HTMLElement;
    if (
      target.closest("input, textarea, [contenteditable]") ||
      event.isComposing
    )
      return;
    const chord = event.metaKey || event.ctrlKey;
    const focused = target.closest<HTMLElement>("[data-line]");
    const entry = entries().find(
      ({ subject }) => subject === focused?.dataset.line,
    );
    const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
    const moves = stops();
    const index = focused ? moves.indexOf(focused) : -1;
    const next = {
      ArrowDown: moves[index + 1],
      ArrowUp: moves[index - 1],
      Home: moves[0],
      End: moves.at(-1),
    }[event.key];
    let act: (() => void) | undefined;
    if (chord || event.altKey) {
      if (key === "z" && chord && !event.shiftKey && undo()) act = back;
    } else if (next) act = () => next.focus();
    else if (key === "s" && event.shiftKey) act = () => skip();
    else if (key === "u" && undo()) act = back;
    else if (entry) {
      if (key === "Enter" && target === focused && !event.repeat)
        act = () => void open(entry);
      else if (key === "s") act = () => skip(entry);
      else if (key === "Backspace" || key === "Delete")
        act = () => dismiss(entry);
      else if (key === "m") act = () => mute(entry);
    } else if (key === "Enter" && target === focused && !event.repeat)
      act = () => target.click();
    if (!act) return;
    event.preventDefault();
    event.stopPropagation();
    if (!event.repeat || next) act();
  };

  const time = (at: number, past: boolean) =>
    past
      ? (now() - at < DAY_MS ? clock : day).format(at)
      : elapsed(at, now()) || "now";

  const Note = (note: { entry: Entry }) => (
    <>
      <p role="status" class="agent-note">
        {notes()[note.entry.subject] ?? ""}
      </p>
      <Show when={results()[note.entry.subject]}>
        {(text) => (
          <div tabindex={0} class="agent-result">
            <Show
              when={
                props.onOpenFolder &&
                note.entry.item?.trustRequired &&
                note.entry.item.path
              }
              fallback={
                <AnswerText text={text()} folder={note.entry.item?.path} />
              }
            >
              {(cwd) => (
                <TrustHelp
                  cwd={cwd()}
                  open={(path) => {
                    props.onOpenFolder?.(path);
                    props.onOpened?.();
                  }}
                />
              )}
            </Show>
          </div>
        )}
      </Show>
    </>
  );

  /**
   * The words of the session. What it needs is said in full, because a cut
   * sentence can hide the question. An answer only shows its beginning.
   */
  const Says = (props: { entry: Entry; rest?: boolean }) => {
    const parts = () => {
      const { say, line } = props.entry;
      if (props.rest) return say.slice(1);
      return line.group === "new" ? say.slice(0, 1) : say;
    };
    return (
      <span class="for-says" data-group={props.entry.line.group}>
        <For each={parts()} keyed={false}>
          {(part) => (
            <span>{part().label ? part().text.slice(1, -1) : part().text}</span>
          )}
        </For>
      </span>
    );
  };

  const facts = (entry: Entry) => entry.facts.join(" · ");
  const Meta = (props: { entry: Entry }) => (
    <span class="for-in">
      {[props.entry.project, ...props.entry.facts].filter(Boolean).join(" · ")}
    </span>
  );

  function Plain(row: { entry: Entry }) {
    const hold = passFocus();
    const line = () => row.entry.line;
    const mark = () =>
      row.entry.unchecked
        ? ""
        : line().group === "new"
          ? ""
          : /failed|lost/.test(line().kind)
            ? "failed"
            : "needs";
    const acts = () => Number(!row.entry.blocked) + Number(row.entry.mutable);
    return (
      <li
        ref={hold}
        data-agent=""
        data-ask={row.entry.key}
        class={["for-line", !!mark() && "agent-card"]}
      >
        <div
          class="agent-head"
          data-mark={mark()}
          data-past={row.entry.unchecked ? "" : undefined}
          style={{ "--acts": `${acts()}` }}
        >
          <button
            type="button"
            data-row=""
            data-line={row.entry.subject}
            class="agent-row"
            aria-label={[
              row.entry.name,
              ...row.entry.say.map(({ label, text }) =>
                label ? `${label} ${text}` : text,
              ),
              row.entry.project,
              facts(row.entry),
              time(line().at, row.entry.unchecked),
            ]
              .filter(Boolean)
              .join(", ")}
            title={[row.entry.name, line().projectRoot].join("\n")}
            onClick={() => {
              if (settled()) void open(row.entry);
            }}
          >
            <span class="agent-mark" data-agent={row.entry.agent}>
              {props.renderIcon(row.entry.agent)}
            </span>
            <span class="for-who">
              <span class="agent-name">{row.entry.name}</span>
            </span>
            <span class="agent-end">
              {time(line().at, row.entry.unchecked)}
            </span>
            <Says entry={row.entry} />
            <Meta entry={row.entry} />
          </button>
          <Show when={acts()}>
            <span class="agent-actions">
              <Show when={row.entry.mutable}>
                <Act
                  label={
                    line().muted
                      ? "Let it leave you messages"
                      : "Stop it from leaving you messages"
                  }
                  keys="M"
                  icon={
                    line().muted ? Notification01Icon : NotificationOff01Icon
                  }
                  onClick={() => mute(row.entry)}
                />
              </Show>
              <Show
                when={line().group === "new"}
                fallback={
                  <Show when={!row.entry.blocked}>
                    <Act
                      label="Dismiss"
                      keys="⌫"
                      icon={Cancel01Icon}
                      onClick={() => dismiss(row.entry)}
                    />
                  </Show>
                }
              >
                <Act
                  label="Skip"
                  keys="S"
                  icon={Tick02Icon}
                  onClick={() => skip(row.entry)}
                />
              </Show>
            </span>
          </Show>
        </div>
        <Show when={entryConsent(line())}>
          <fieldset
            class="agent-request-actions"
            aria-label={`${row.entry.name}: work with other agents`}
          >
            <Button
              type="button"
              size="xs"
              disabled={!!deciding()}
              onClick={() => void decide(row.entry, true)}
            >
              Allow
            </Button>
            <Button
              type="button"
              size="xs"
              variant="outline"
              disabled={!!deciding()}
              onClick={() => void decide(row.entry, false)}
            >
              Don't allow
            </Button>
          </fieldset>
        </Show>
        <Note entry={row.entry} />
      </li>
    );
  }

  function Card(row: { entry: Entry }) {
    const hold = passFocus();
    return (
      <li
        ref={hold}
        data-agent=""
        data-line={row.entry.subject}
        data-ask={row.entry.key}
        tabindex={-1}
        class="agent-card"
      >
        {/* New controls for every request, so nothing meant for one reaches the next. */}
        <For
          each={row.entry.ask ? [row.entry.ask] : []}
          keyed={(ask) => ask.id}
        >
          {(ask) => (
            <AgentCard
              ask={ask()}
              name={row.entry.name}
              lead={row.entry.lead}
              project={row.entry.project}
              time={time(row.entry.line.at, false)}
              agent={row.entry.agent}
              icon={props.renderIcon(row.entry.agent)}
              movedAt={movedAt()}
              openTerminal={async () => void (await open(row.entry))}
            />
          )}
        </For>
        <Says entry={row.entry} rest />
        <Show when={row.entry.facts.length}>
          <span class="for-in for-facts">{facts(row.entry)}</span>
        </Show>
        <Note entry={row.entry} />
      </li>
    );
  }

  const group = (entries: () => Entry[]) => (
    <ul>
      <For each={entries()} keyed={(entry) => entry.subject}>
        {(entry) => (
          <Show when={entry().ask} fallback={<Plain entry={entry()} />}>
            <Card entry={entry()} />
          </Show>
        )}
      </For>
    </ul>
  );

  /** One session in one line. Only a click on it leads there. */
  const Short = (row: { each: Busy; past?: boolean }) => (
    <li>
      <div
        class="agent-head"
        data-mark={row.past ? "" : "working"}
        data-past={row.past ? "" : undefined}
      >
        <button
          type="button"
          data-row=""
          data-line={row.each.key}
          class="agent-row for-short"
          title={row.each.name}
          onClick={() => void go(row.each.key, row.each.row)}
        >
          <span class="agent-mark" data-agent={row.each.agent}>
            {props.renderIcon(row.each.agent)}
          </span>
          <span class="agent-name">{row.each.name}</span>
          <span class="agent-end">
            <Show when={row.each.since}>
              {(since) => <span>{elapsed(since(), now()) || "now"}</span>}
            </Show>
            <Show when={!row.past}>
              <i />
            </Show>
          </span>
        </button>
      </div>
      <p role="status" class="agent-note">
        {notes()[row.each.key] ?? ""}
      </p>
    </li>
  );
  const [everyone, setEveryone] = createSignal(false);
  const busy = () =>
    everyone() ? list().working : list().working.slice(0, BUSY);
  const nothing = () =>
    !entries().length &&
    !list().outside.length &&
    !list().lost.length &&
    !list().working.length;

  return (
    <section
      ref={root}
      tabindex={-1}
      data-for-you=""
      aria-label="For you"
      class="for-you"
      onKeyDown={onKeyDown}
      onPointerEnter={() => point(true)}
      onPointerMove={() => point(true)}
      onPointerLeave={() => point(false)}
    >
      <Show when={nothing()}>
        <EmptyState
          icon={Notification01Icon}
          title={props.scanned ? "All caught up" : "Nothing needs you in Terax"}
        />
      </Show>
      <Show when={list().needs.length}>
        <h2 class="agent-label">
          Needs you <span class="for-count">{attention.value?.needsCount}</span>
        </h2>
        {group(() => list().needs)}
      </Show>
      <Show when={list().outside.length}>
        <h2 class="agent-label">Waiting elsewhere</h2>
        <ul>
          <For each={list().outside} keyed={(each) => each.key}>
            {(each) => (
              <li ref={passFocus()}>
                <div class="agent-head">
                  <button
                    type="button"
                    data-row=""
                    data-line={each().key}
                    class="agent-row for-short"
                    aria-label={`${each().name}, waiting, ${each().place}`}
                    onClick={() => {
                      if (settled()) void go(each().key, each().key);
                    }}
                  >
                    <span class="agent-mark" data-agent={each().agent}>
                      {props.renderIcon(each().agent)}
                    </span>
                    <span class="agent-name">{each().name}</span>
                    <span class="agent-end">
                      {each().place}
                      <Icon
                        icon={ArrowUpRight01Icon}
                        size={12}
                        strokeWidth={1.75}
                      />
                    </span>
                  </button>
                </div>
                <p role="status" class="agent-note">
                  {notes()[each().key] ?? ""}
                </p>
              </li>
            )}
          </For>
        </ul>
      </Show>
      <Show when={list().fresh.length}>
        <div class="agent-label for-head">
          <h2>New</h2>
          <button
            ref={passFocus()}
            type="button"
            class="agent-more"
            title={`Skip all (${IS_MAC ? "⇧S" : "Shift+S"})`}
            onClick={() => skip()}
          >
            Skip all
          </button>
        </div>
        {group(shown)}
        <Show when={list().fresh.length > shown().length}>
          <button
            type="button"
            data-row=""
            class="agent-more"
            onClick={() => setAll(true)}
          >
            Show {list().fresh.length - shown().length} more
          </button>
        </Show>
      </Show>
      <Show when={list().unchecked.length || list().lost.length}>
        <h2 class="agent-label">Not checked yet</h2>
        {group(() => list().unchecked)}
        <ul>
          <For each={list().lost} keyed={(each) => each.key}>
            {(each) => <Short each={each()} past />}
          </For>
        </ul>
      </Show>
      <Show when={list().working.length}>
        <h2 class="agent-label">Working</h2>
        <ul>
          <For each={busy()} keyed={(each) => each.key}>
            {(each) => <Short each={each()} />}
          </For>
        </ul>
        <Show when={list().working.length > busy().length}>
          <button
            type="button"
            data-row=""
            class="agent-more"
            onClick={() => setEveryone(true)}
          >
            Show {list().working.length - busy().length} more
          </button>
        </Show>
      </Show>
      <div role="status" class="for-undo">
        <Show when={undo()}>
          {(last) => (
            <>
              <span>{last().text}</span>
              <button
                ref={passFocus()}
                type="button"
                title="Undo (U)"
                onClick={back}
              >
                Undo
              </button>
            </>
          )}
        </Show>
      </div>
    </section>
  );
}
