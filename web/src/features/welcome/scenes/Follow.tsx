import "@/features/agents/mark.css";
import { AgentMark } from "@/features/header/AgentMark";
import { FileIcon } from "@/ui/FileIcon";
import { Icon } from "@/ui/Icon";
import { Spinner } from "@/ui/spinner";
import { RefreshIcon, Target02Icon } from "@hugeicons/core-free-icons";
import { createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { Code, piece } from "./Code";
import { createTimers } from "./play";

const FILES = [
  {
    name: "total.ts",
    hunk: piece(
      " export function total(lines: Line[]) {",
      "   let sum = 0;",
      "   for (const { sku, quantity } of lines) {",
      "+    const rate = rates[sku] ?? 10;",
      "+    const rebate = quantity >= 10 ? 0.9 : 1;",
      "+    sum += rate * rebate * quantity;",
      "   }",
      "   return sum;",
      " }",
    ),
  },
  {
    name: "total.test.ts",
    hunk: piece(
      ' import { total } from "./total";',
      " ",
      '+it("gives a rebate from ten pieces on", () => {',
      '+  const rope = { sku: "rope", quantity: 10 };',
      "+",
      "+  expect(total([rope])).toBe(90);",
      "+});",
    ),
  },
];
/** Every new line in the order the agent writes them: file, then line. */
const EDITS = FILES.flatMap(({ hunk }, file) =>
  hunk.lines.flatMap((line, index) =>
    line.kind === "add" ? [[file, index] as const] : [],
  ),
);

/** An agent writes in two files. Followed, the view goes where it goes. */
export function FollowScene() {
  const [written, setWritten] = createSignal(0);
  const [follow, setFollow] = createSignal(true);
  const [picked, setPicked] = createSignal(0);
  const { after, clear } = createTimers();
  const still = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
  const write = (count: number) => {
    setWritten(count);
    if (count < EDITS.length)
      after(count === 3 ? 1100 : 750, () => write(count + 1));
  };
  const play = () => {
    clear();
    setFollow(true);
    if (still) setWritten(EDITS.length);
    else {
      setWritten(0);
      after(700, () => write(1));
    }
  };
  onSettled(play);
  const last = () => EDITS[written() - 1];
  const at = createMemo(() => (follow() ? (last()?.[0] ?? 0) : picked()));
  const count = (file: number) =>
    EDITS.slice(0, written()).filter(([of]) => of === file).length;
  const look = (file: number) => {
    setPicked(file);
    setFollow(false);
  };
  return (
    <div class="wl-window">
      <div class="wl-bar">
        <For each={FILES}>
          {(file, index) => (
            <button
              type="button"
              class="wl-file"
              aria-pressed={at() === index() ? "true" : "false"}
              onClick={() => look(index())}
            >
              <FileIcon name={file.name} />
              {file.name}
              <Show when={count(index())}>
                {(lines) => <span class="wl-plus">+{lines()}</span>}
              </Show>
            </button>
          )}
        </For>
        <span class="wl-gap" />
        <Show when={written() === EDITS.length}>
          <button
            type="button"
            class="wl-icon"
            aria-label="Play again"
            title="Play again"
            onClick={play}
          >
            <Icon icon={RefreshIcon} size={14} strokeWidth={1.75} />
          </button>
        </Show>
        <button
          type="button"
          class="wl-follow"
          aria-pressed={follow() ? "true" : "false"}
          onClick={() => {
            setPicked(at());
            setFollow(!follow());
          }}
        >
          <Icon icon={Target02Icon} size={14} strokeWidth={1.75} />
          Follow
        </button>
      </div>
      <For each={FILES}>
        {(file, index) => (
          <Show when={at() === index()}>
            <Code
              hunk={file.hunk}
              file={file.name}
              fresh={last()?.[0] === index() ? last()?.[1] : undefined}
              shown={(line) =>
                file.hunk.lines[line].kind !== "add" ||
                EDITS.slice(0, written()).some(
                  ([of, on]) => of === index() && on === line,
                )
              }
            />
          </Show>
        )}
      </For>
      <div class="wl-sent">
        <span class="agent-mark" data-agent="claude">
          <AgentMark agent="claude" size={15} />
        </span>
        <span>
          {written() === EDITS.length
            ? "Rebate and its test are in"
            : `Writing ${FILES[last()?.[0] ?? 0].name}`}
        </span>
        <Show
          when={written() < EDITS.length}
          fallback={<span class="wl-done">Done</span>}
        >
          <Spinner class="size-3.5 text-muted-foreground" />
        </Show>
      </div>
    </div>
  );
}
