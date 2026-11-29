import { commands, type WorkspaceEnv } from "@/core/commands";
import { checkReadable } from "@shared/modules/ai/lib/security";
import { createEffect, createSignal } from "solid-js";

interface Trigger {
  start: number;
  end: number;
  kind: string;
  query: string;
}

export function composerTrigger(
  text: string,
  caret: number,
): Trigger | undefined {
  const before = text.slice(0, caret);
  const match = /(?:^|\s)([@#])([^\s@#]*)$/.exec(before);
  if (!match) return;
  return {
    start: caret - match[2].length - 1,
    end: caret,
    kind: match[1],
    query: match[2],
  };
}

interface Choice {
  label: string;
  token: string;
  path?: string;
}

const builtins: Choice[] = [
  { label: "Initialize workspace", token: "#init" },
  { label: "Plan mode", token: "#plan" },
  { label: "Delegate to Claude Code", token: "#claude-code" },
];

export function createComposerPicker(
  root: () => string | null | undefined,
  env: () => WorkspaceEnv | null | undefined,
) {
  const [trigger, setTrigger] = createSignal<Trigger>();
  const [choices, setChoices] = createSignal<Choice[]>([]);
  const [index, setIndex] = createSignal(0);
  const requestKey = crypto.randomUUID();
  createEffect(
    () => ({ match: trigger(), path: root(), workspace: env() }),
    ({ match, path, workspace }) => {
      let current = true;
      setIndex(0);
      setChoices([]);
      if (!match) return;
      const query = match.query.toLowerCase();
      const filter = (values: Choice[]) =>
        values
          .filter(
            (v) =>
              v.token.toLowerCase().includes(query) ||
              v.label.toLowerCase().includes(query),
          )
          .slice(0, 12);
      if (match.kind === "#") setChoices(filter(builtins));
      const timer = setTimeout(async () => {
        try {
          if (match.kind === "@") {
            if (!path) return;
            const files = await commands.fsSearch(
              path,
              match.query,
              12,
              workspace ?? null,
              false,
              requestKey,
              true,
              false,
            );
            if (current && !files.cancelled)
              setChoices(
                files.hits
                  .filter((f) => checkReadable(f.path).ok)
                  .map((f) => ({ label: f.rel, token: f.name, path: f.path })),
              );
          } else {
            const snippets = await commands.aiSnippetsLoad();
            const values = snippets.flatMap((s) =>
              s &&
              typeof s === "object" &&
              !Array.isArray(s) &&
              typeof s.handle === "string" &&
              typeof s.name === "string"
                ? [{ label: s.name, token: `#${s.handle}` }]
                : [],
            );
            if (current) setChoices(filter([...builtins, ...values]));
          }
        } catch {
          /* Manual file paths and typed handles remain available. */
        }
      }, 100);
      return () => {
        current = false;
        clearTimeout(timer);
      };
    },
  );
  return { trigger, setTrigger, choices, index, setIndex };
}
