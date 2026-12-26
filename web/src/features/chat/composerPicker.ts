import { commands, type WorkspaceEnv } from "@/core/commands";
import { checkReadable } from "@/core/pathReadPolicy";
import { createEffect, createSignal } from "solid-js";

interface Trigger {
  start: number;
  end: number;
  kind: "@" | "#" | "/";
  query: string;
}

export function composerTrigger(
  text: string,
  caret: number,
): Trigger | undefined {
  const before = text.slice(0, caret);
  const match = /(?:^|\s)(?:@([^\s@]*)|([#/])([a-z0-9-]*))$/i.exec(before);
  if (!match) return;
  const query = match[1] ?? match[3];
  const kind = match[2] === "/" ? "/" : match[2] === "#" ? "#" : "@";
  const suffix =
    kind === "@" ? "" : (/^[a-z0-9-]*/i.exec(text.slice(caret))?.[0] ?? "");
  return {
    start: caret - query.length - 1,
    end: caret + suffix.length,
    kind,
    query,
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
  const [searching, setSearching] = createSignal(false);
  const [fileResult, setFileResult] = createSignal<{
    match: Trigger;
    path: string;
    distro: string | undefined;
  }>();
  let fileRoot: string | null | undefined;
  let fileDistro: string | undefined;
  const requestKey = crypto.randomUUID();
  createEffect(
    () => ({ match: trigger(), path: root(), workspace: env() }),
    ({ match, path, workspace }) => {
      let current = true;
      setIndex(0);
      setFileResult(undefined);
      const distro = workspace?.kind === "wsl" ? workspace.distro : undefined;
      const reuseFiles =
        match?.kind === "@" && path === fileRoot && distro === fileDistro;
      fileRoot = match?.kind === "@" ? path : undefined;
      fileDistro = match?.kind === "@" ? distro : undefined;
      if (!reuseFiles || !match) setChoices([]);
      setSearching(match?.kind === "@" && Boolean(path));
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
      if (match.kind !== "@") {
        setChoices(
          filter(
            match.kind === "/"
              ? builtins.map((item) => ({
                  ...item,
                  token: `/${item.token.slice(1)}`,
                }))
              : builtins,
          ),
        );
        if (match.kind === "/") return;
      } else if (!path) {
        setChoices([]);
        return;
      }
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
            if (current) {
              setFileResult({ match, path, distro });
              setChoices(
                (files.cancelled ? [] : files.hits)
                  .filter((f) => checkReadable(f.path).ok)
                  .map((f) => ({ label: f.rel, token: f.name, path: f.path })),
              );
            }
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
          if (current && match.kind === "@") setChoices([]);
        } finally {
          if (current && match.kind === "@") setSearching(false);
        }
      }, 100);
      return () => {
        current = false;
        clearTimeout(timer);
      };
    },
  );
  return {
    trigger,
    setTrigger: (next?: Trigger) =>
      setTrigger((previous) =>
        previous?.kind === next?.kind &&
        previous?.start === next?.start &&
        previous?.end === next?.end &&
        previous?.query === next?.query
          ? previous
          : next,
      ),
    choices,
    canAccept: () => {
      const match = trigger();
      if (match?.kind !== "@") return true;
      const result = fileResult();
      const workspace = env();
      const distro = workspace?.kind === "wsl" ? workspace.distro : undefined;
      return (
        result?.match === match &&
        result.path === root() &&
        result.distro === distro
      );
    },
    searching,
    index,
    setIndex,
  };
}
