import type { ItemDoor } from "@/features/github/door";
import { numbersIn } from "@/features/github/lib/links";
import { writeClipboardText } from "@/core/textClipboard";
import { Button } from "@/ui/button";
import { dynamic } from "@solidjs/web";
import { openUrl } from "@tauri-apps/plugin-opener";
import { lexer, type MarkedToken, type Token } from "marked";
import {
  createContext,
  createEffect,
  createMemo,
  createSignal,
  For,
  onCleanup,
  Show,
  useContext,
} from "solid-js";

export type InsertCommand = (
  command: string,
) => boolean | void | Promise<boolean> | Promise<void>;

const RunShell = createContext<() => InsertCommand | undefined>();
/** A number inside a link belongs to that link. */
const InLink = createContext(false);
const Items = createContext<() => ItemDoor | undefined>();
const SHELL_LANGUAGE =
  /^(?:sh|shell|shellscript|console|bash|zsh|fish|posix|ps|ps1|powershell|pwsh|cmd|bat|batch)$/i;

interface MarkdownBlocks {
  text: string;
  offset: number;
  settled: Token[];
  tail: Token[];
}

function tokenize(text: string, previous?: MarkdownBlocks): MarkdownBlocks {
  const append =
    previous && previous.offset > 0 && text.startsWith(previous.text);
  const start = append ? previous.offset : 0;
  const tail = lexer(text.slice(start));
  let boundary = 0;
  let offset = start;
  // A blank line separates closed blocks. Keep the final block and immediate
  // separator available so the tokenizer can extend a list or paragraph.
  let position = start;
  for (let index = 0; index < tail.length - 2; index++) {
    const token = tail[index];
    position += token.raw.length;
    if (token.type === "space" && /\n[ \t]*\n/.test(token.raw)) {
      boundary = index + 1;
      offset = position;
    }
  }
  return {
    text,
    offset,
    settled: [...(append ? previous.settled : []), ...tail.slice(0, boundary)],
    tail: tail.slice(boundary),
  };
}

export function ChatMarkdown(props: {
  text: string;
  streaming?: boolean;
  onRunInTerminal?: InsertCommand;
  /** Where pull requests and issues named in the text can open. */
  items?: ItemDoor;
  onError?: (error: unknown) => void;
}) {
  const blocks = createMemo<MarkdownBlocks>((previous) =>
    props.streaming
      ? tokenize(props.text, previous)
      : { text: props.text, offset: 0, settled: lexer(props.text), tail: [] },
  );
  return (
    <RunShell value={() => props.onRunInTerminal}>
      <Items value={() => props.items}>
        <div class="flex min-w-0 flex-col gap-2 whitespace-normal wrap-anywhere">
          <TokensView
            tokens={blocks().settled}
            highlight
            onError={props.onError}
          />
          <TokensView tokens={blocks().tail} onError={props.onError} />
        </div>
      </Items>
    </RunShell>
  );
}

function TokensView(props: {
  highlight?: boolean;
  tokens: Token[];
  onError?: (error: unknown) => void;
}) {
  return (
    <For each={props.tokens}>
      {(token) => (
        <TokenView
          token={token as MarkedToken}
          highlight={props.highlight}
          onError={props.onError}
        />
      )}
    </For>
  );
}

function TokenView(props: {
  highlight?: boolean;
  token: MarkedToken;
  onError?: (error: unknown) => void;
}) {
  // Tokens in this list are keyed by identity. A token's contents never change
  // once the lexer returns it, even when an open block is replaced.
  const runInTerminal = useContext(RunShell);
  const items = useContext(Items);
  const token = () => props.token;
  const children = () => {
    const part = token();
    return "tokens" in part && part.tokens ? (
      <TokensView
        tokens={part.tokens}
        highlight={props.highlight}
        onError={props.onError}
      />
    ) : part.type === "text" ? (
      <PlainText text={part.text} />
    ) : "text" in part ? (
      part.text
    ) : null;
  };
  const Link = (link: {
    href: string;
    label: () => ReturnType<typeof children>;
  }) => (
    <Show when={/^https?:\/\//i.test(link.href)} fallback={link.label()}>
      <a
        href={link.href}
        class="text-primary underline underline-offset-2"
        onClick={(event) => {
          event.preventDefault();
          void Promise.resolve(items?.()?.link(link.href))
            .then((opened) => (opened ? undefined : openUrl(link.href)))
            .catch((error: unknown) => props.onError?.(error));
        }}
      >
        <InLink value={true}>{link.label()}</InLink>
      </a>
    </Show>
  );
  const render = () => {
    const part = token();
    switch (part.type) {
      case "heading": {
        const Heading = dynamic(() => `h${part.depth}` as "h1", {
          static: true,
        });
        return (
          <Heading
            class={
              part.depth <= 2 ? "text-base font-semibold" : "font-semibold"
            }
          >
            {children()}
          </Heading>
        );
      }
      case "paragraph":
        return <p>{children()}</p>;
      case "strong":
        return <strong>{children()}</strong>;
      case "em":
        return <em>{children()}</em>;
      case "del":
        return <del>{children()}</del>;
      case "blockquote":
        return (
          <blockquote class="border-l-2 border-border pl-3 text-muted-foreground">
            {children()}
          </blockquote>
        );
      case "br":
        return <br />;
      case "hr":
        return <hr class="border-border" />;
      case "codespan":
        return (
          <code class="rounded bg-muted/70 px-1 py-0.5 font-mono text-[11px]">
            {part.text}
          </code>
        );
      case "code":
        return (
          <div class="overflow-hidden rounded-md border border-border/50 bg-muted/30">
            <CodeActions
              text={part.text}
              language={part.lang}
              insert={
                props.highlight &&
                SHELL_LANGUAGE.test(part.lang?.trim().split(/\s+/)[0] ?? "") &&
                part.text.trim()
                  ? runInTerminal?.()
                  : undefined
              }
              onError={props.onError}
            />
            <FencedCode
              text={part.text}
              lang={part.lang}
              highlight={props.highlight}
            />
          </div>
        );
      case "list": {
        const List = dynamic(() => (part.ordered ? "ol" : "ul"), {
          static: true,
        });
        return (
          <List
            class={part.ordered ? "list-decimal pl-5" : "list-disc pl-5"}
            start={part.start || undefined}
          >
            <For each={part.items}>
              {(item) => (
                <li class="pl-0.5">
                  <TokensView
                    tokens={item.tokens}
                    highlight={props.highlight}
                    onError={props.onError}
                  />
                </li>
              )}
            </For>
          </List>
        );
      }
      case "checkbox":
        return (
          <span
            role="img"
            aria-label={part.checked ? "Completed" : "Incomplete"}
          >
            {part.checked ? "☑ " : "☐ "}
          </span>
        );
      case "table":
        return (
          <div class="overflow-auto">
            <table class="min-w-full border-collapse border border-border text-left">
              <thead>
                <tr>
                  <For each={part.header}>
                    {(cell) => (
                      <th
                        style={{ "text-align": cell.align ?? undefined }}
                        class="border border-border px-1.5 py-1"
                      >
                        <TokensView
                          tokens={cell.tokens}
                          onError={props.onError}
                        />
                      </th>
                    )}
                  </For>
                </tr>
              </thead>
              <tbody>
                <For each={part.rows}>
                  {(row) => (
                    <tr>
                      <For each={row}>
                        {(cell) => (
                          <td
                            style={{ "text-align": cell.align ?? undefined }}
                            class="border border-border px-1.5 py-1"
                          >
                            <TokensView
                              tokens={cell.tokens}
                              onError={props.onError}
                            />
                          </td>
                        )}
                      </For>
                    </tr>
                  )}
                </For>
              </tbody>
            </table>
          </div>
        );
      case "link":
        return <Link href={part.href} label={children} />;
      case "image":
        return <Link href={part.href} label={() => part.text || part.href} />;
      case "text":
      case "html":
      case "escape":
        return children();
      default:
        return null;
    }
  };
  return <>{render()}</>;
}

/** Text with `#123` as a link where that means something. */
function PlainText(props: { text: string }) {
  const items = useContext(Items);
  const inLink = useContext(InLink);
  const parts = createMemo(() => {
    const { text } = props;
    const numbers = !inLink && items?.()?.number ? numbersIn(text) : [];
    let from = 0;
    const parts = numbers.flatMap(({ start, end, number }) => {
      const before = text.slice(from, start);
      from = end;
      return [before, number];
    });
    return [...parts, text.slice(from)];
  });
  return (
    <For each={parts()}>
      {(part) =>
        typeof part === "string" ? (
          part
        ) : (
          <button
            type="button"
            class="text-primary underline underline-offset-2"
            onClick={() => items?.()?.number?.(part)}
          >
            #{part}
          </button>
        )
      }
    </For>
  );
}

function FencedCode(props: {
  text: string;
  lang?: string;
  highlight?: boolean;
}) {
  let code!: HTMLElement;
  createEffect(
    () => [props.text, props.highlight && props.lang] as const,
    ([text, lang]) => {
      code.textContent = text;
      if (!lang || text.length > 100_000) return;
      let stale = false;
      void import("@/core/codeHighlight")
        .then(({ highlightInto }) =>
          highlightInto(code, text, lang, () => stale),
        )
        .catch(() => {});
      return () => {
        stale = true;
      };
    },
  );
  return (
    <pre class="overflow-auto p-2 font-mono text-[11px]">
      <code ref={code} />
    </pre>
  );
}

function CodeActions(props: {
  text: string;
  language?: string;
  insert?: InsertCommand;
  onError?: (error: unknown) => void;
}) {
  const [copied, setCopied] = createSignal(false);
  const [sent, setSent] = createSignal(false);
  let copyTimer: ReturnType<typeof setTimeout>;
  let sendTimer: ReturnType<typeof setTimeout>;
  let disposed = false;
  onCleanup(() => {
    disposed = true;
    clearTimeout(copyTimer);
    clearTimeout(sendTimer);
  });
  return (
    <div class="flex justify-between border-b border-border/50 px-2 py-0.5 text-[10.5px] text-muted-foreground">
      <span>{props.language || "Code"}</span>
      <div class="flex items-center gap-1">
        <Show when={props.insert}>
          <Button
            type="button"
            size="xs"
            variant="ghost"
            aria-label={sent() ? "Sent" : "Insert into active terminal"}
            onClick={async () => {
              try {
                const insert = props.insert;
                if (!insert || (await insert(props.text)) === false || disposed)
                  return;
                setSent(true);
                clearTimeout(sendTimer);
                sendTimer = setTimeout(() => setSent(false), 1500);
              } catch (error) {
                if (!disposed) props.onError?.(error);
              }
            }}
          >
            {sent() ? "Sent" : "Run"}
          </Button>
        </Show>
        <Button
          type="button"
          variant="ghost"
          size="xs"
          onClick={async () => {
            try {
              await writeClipboardText(props.text);
              if (disposed) return;
              setCopied(true);
              clearTimeout(copyTimer);
              copyTimer = setTimeout(() => setCopied(false), 1500);
            } catch (error) {
              if (!disposed) props.onError?.(error);
            }
          }}
        >
          {copied() ? "Copied" : "Copy code"}
        </Button>
      </div>
    </div>
  );
}
