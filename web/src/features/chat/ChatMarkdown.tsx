import type { HighlightedNode } from "@/core/codeHighlight";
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
  onError?: (error: unknown) => void;
}) {
  const blocks = createMemo<MarkdownBlocks>((previous) =>
    props.streaming
      ? tokenize(props.text, previous)
      : { text: props.text, offset: 0, settled: lexer(props.text), tail: [] },
  );
  return (
    <RunShell value={() => props.onRunInTerminal}>
      <div class="flex min-w-0 flex-col gap-2 whitespace-normal wrap-anywhere">
        <TokensView
          tokens={blocks().settled}
          highlight
          onError={props.onError}
        />
        <TokensView tokens={blocks().tail} onError={props.onError} />
      </div>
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
  const token = () => props.token;
  const children = () => {
    const part = token();
    return "tokens" in part && part.tokens ? (
      <TokensView
        tokens={part.tokens}
        highlight={props.highlight}
        onError={props.onError}
      />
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
          void openUrl(link.href).catch((error: unknown) =>
            props.onError?.(error),
          );
        }}
      >
        {link.label()}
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

function FencedCode(props: {
  text: string;
  lang?: string;
  highlight?: boolean;
}) {
  const [nodes, setNodes] = createSignal<HighlightedNode[] | null>(null);
  createEffect(
    () =>
      props.highlight && props.lang && props.text.length <= 100_000
        ? { text: props.text, lang: props.lang }
        : undefined,
    (source) => {
      setNodes(null);
      if (!source) return;
      let stale = false;
      void import("@/core/codeHighlight")
        .then(({ highlight }) => highlight(source.text, source.lang))
        .then((result) => {
          if (!stale) setNodes(result);
        })
        .catch(() => {});
      return () => {
        stale = true;
      };
    },
  );
  return (
    <pre class="overflow-auto p-2 font-mono text-[11px]">
      <code>
        <Show when={nodes()} fallback={props.text}>
          {(tokens) => (
            <For each={tokens()}>
              {(node) =>
                node.kind === "break" ? (
                  "\n"
                ) : (
                  <span class={node.cls || undefined}>{node.value}</span>
                )
              }
            </For>
          )}
        </Show>
      </code>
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
              if (!navigator.clipboard) return;
              await navigator.clipboard.writeText(props.text);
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
