import { hunkColours } from "@/features/review/lib/highlight";
import type { Hunk } from "@/features/review/lib/rows";
import { type Element, For, Show } from "solid-js";

type Kind = "add" | "remove" | "context";

/** Invented code. A leading + or - marks a change. */
export function piece(...text: string[]): Hunk {
  return {
    lines: text.map((line) => ({
      text: line.slice(1),
      kind: ({ "+": "add", "-": "remove" }[line[0]] ?? "context") as Kind,
    })),
  } as Hunk;
}

/** Lines as the review shows them, coloured the same way. */
export function Code(props: {
  hunk: Hunk;
  file: string;
  shown?: (index: number) => boolean;
  fresh?: number;
  after?: (index: number) => Element;
}) {
  const colours = () => hunkColours(props.hunk, props.file)();
  const number = (index: number) =>
    props.hunk.lines
      .slice(0, index + 1)
      .filter(
        (line, at) => line.kind !== "remove" && (props.shown?.(at) ?? true),
      ).length;
  return (
    <div class="wl-code">
      <For each={props.hunk.lines}>
        {(line, index) => (
          <Show when={props.shown?.(index()) ?? true}>
            <div
              class="wl-line"
              data-kind={line.kind}
              data-fresh={props.fresh === index() ? "" : undefined}
            >
              <span class="wl-no">
                {line.kind === "remove" ? "" : number(index())}
              </span>
              <span class="wl-sign">
                {{ add: "+", remove: "−", context: "" }[line.kind as Kind]}
              </span>
              <code>
                <For
                  each={colours()?.[index()] ?? [{ text: line.text, cls: "" }]}
                >
                  {(part) => <span class={part.cls}>{part.text}</span>}
                </For>
              </code>
              {props.after?.(index())}
            </div>
          </Show>
        )}
      </For>
    </div>
  );
}
