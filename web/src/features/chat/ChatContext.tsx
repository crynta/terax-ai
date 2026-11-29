import { ChromePopover } from "@/features/header/ChromePopover";
import { Button } from "@/ui/button";
import { estimateCost } from "@shared/modules/ai/config";
import { createMemo, Show } from "solid-js";
import type { ChatMessage, TokenUsage } from "./turnView";

const compact = new Intl.NumberFormat("en-US", {
  notation: "compact",
  maximumFractionDigits: 1,
});
const percent = new Intl.NumberFormat("en-US", {
  style: "percent",
  maximumFractionDigits: 1,
});

function sum(left: number | undefined, right: number | undefined) {
  if (left === undefined && right === undefined) return undefined;
  return (left ?? 0) + (right ?? 0);
}

function combine(left: TokenUsage, right: TokenUsage): TokenUsage {
  return {
    inputTokens: sum(left.inputTokens, right.inputTokens),
    outputTokens: sum(left.outputTokens, right.outputTokens),
    cachedInputTokens: sum(left.cachedInputTokens, right.cachedInputTokens),
  };
}

function stats(messages: ChatMessage[]) {
  let characters = 0;
  let total: TokenUsage = {};
  let last: TokenUsage | undefined;
  for (const message of messages) {
    if (message.usage) {
      total = combine(total, message.usage);
      if (message.usage.inputTokens !== undefined) last = message.usage;
    }
    for (const part of message.parts) {
      if (typeof part.text === "string") characters += part.text.length;
    }
  }
  return { characters, total, last };
}

export function ChatContext(props: {
  history: ChatMessage[];
  projected: ChatMessage[];
  latestTurn: ChatMessage[];
  modelName: string;
  lastTurnModelId?: string;
  limit: number;
}) {
  const history = createMemo(() => stats(props.history));
  const projected = createMemo(() => stats(props.projected));
  const native = () => projected().last ?? history().last;
  const total = createMemo(() => combine(history().total, projected().total));
  const estimated = () =>
    Math.ceil((history().characters + projected().characters) / 4);
  const used = () => native()?.inputTokens ?? estimated();
  const ratio = () => used() / Math.max(1, props.limit);
  const ring = () => Math.min(1, ratio()) * 360;
  const lastCached = () => native()?.cachedInputTokens;
  const cacheRate = () => {
    const { inputTokens, cachedInputTokens } = total();
    return inputTokens && cachedInputTokens !== undefined
      ? percent.format(cachedInputTokens / inputTokens)
      : undefined;
  };
  const cost = createMemo(() => {
    if (!props.lastTurnModelId) return;
    const { inputTokens, outputTokens, cachedInputTokens } = stats(
      props.latestTurn,
    ).total;
    if (
      inputTokens === undefined ||
      outputTokens === undefined ||
      cachedInputTokens === undefined
    )
      return;
    const value = estimateCost(props.lastTurnModelId, {
      inputTokens,
      outputTokens,
      cachedInputTokens,
    });
    return value === null
      ? undefined
      : `$${value.toFixed(value < 0.01 ? 4 : 2)}`;
  });

  return (
    <ChromePopover
      label="Model context usage"
      class="w-64 divide-y divide-border"
      trigger={({ id, open, toggle }) => (
        <Button
          type="button"
          size="xs"
          variant="ghost"
          aria-label="Model context usage"
          aria-haspopup="dialog"
          aria-controls={id}
          aria-expanded={open() ? "true" : "false"}
          class="h-6 gap-1 px-1 text-[10.5px] text-muted-foreground"
          onClick={toggle}
        >
          {percent.format(ratio())}
          <span
            aria-hidden="true"
            class="flex size-4 items-center justify-center rounded-full"
            style={{
              background: `conic-gradient(currentColor ${ring()}deg, var(--border) 0deg)`,
            }}
          >
            <span class="size-3 rounded-full bg-card" />
          </span>
        </Button>
      )}
    >
      {() => (
        <>
          <div class="space-y-1.5 p-3">
            <div class="flex justify-between text-xs">
              <span>{percent.format(ratio())}</span>
              <span class="font-mono text-muted-foreground">
                {compact.format(used())} / {compact.format(props.limit)}
              </span>
            </div>
            <progress
              class="block h-1.5 w-full accent-current"
              aria-label="Context usage"
              value={Math.min(used(), props.limit)}
              max={props.limit}
            />
          </div>
          <dl class="space-y-1 p-3 text-[11px]">
            <Row label="Model" value={props.modelName || undefined} />
            <Row
              label={native() ? "Last request" : "Estimated context"}
              value={compact.format(used())}
            />
            <Row label="Of which cached" value={format(lastCached())} />
            <Row label="Session input" value={format(total().inputTokens)} />
            <Row label="Session output" value={format(total().outputTokens)} />
            <Row label="Cache hit" value={cacheRate()} />
            <Row label="Last turn cost" value={cost()} />
            <Row label="Window" value={compact.format(props.limit)} />
          </dl>
          <p class="bg-secondary p-2 text-[10px] text-muted-foreground">
            {native()
              ? "Last request reflects the current context. Session totals cover reported usage."
              : "Context size is estimated from conversation text."}
          </p>
        </>
      )}
    </ChromePopover>
  );
}

function format(value?: number) {
  return value === undefined ? undefined : compact.format(value);
}

function Row(props: { label: string; value?: string }) {
  return (
    <Show when={props.value}>
      <div class="flex items-center justify-between gap-2">
        <dt class="text-muted-foreground">{props.label}</dt>
        <dd class="truncate font-mono" title={props.value}>
          {props.value}
        </dd>
      </div>
    </Show>
  );
}
