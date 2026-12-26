const SHOW_MS = 3000;
const CHECK_MS = 5000;

type Run = {
  program: string;
  shown?: boolean;
  timer?: ReturnType<typeof setTimeout>;
  hidden(): boolean;
  alive(): Promise<boolean>;
};

// A quoted value may hold blanks, so a part that does not fit a rule ends the search.
const VALUE = String.raw`(?:[^\s"'\\$\`;&|<>()]*|"[^"\\$\`]*"|'[^']*')`;
const ASSIGN = new RegExp(`^[A-Za-z_]\\w*=${VALUE}\\s+`);
const GO = new RegExp(`^cd\\s+${VALUE}\\s*&&\\s*`);
const WRAP = /^(?:sudo|env|command|exec|nohup|time)\s+(?=[\w./~])/;
const WORDS = new Set(
  "cd for while until if case repeat select foreach function begin switch".split(
    " ",
  ),
);

/**
 * The program of a command line and nothing else of it: arguments can hold
 * secrets. Several commands in one line give no answer, because the shell does
 * not say which of them is running.
 */
export function programOf(command: string): string | undefined {
  let rest = command.trim().replace(GO, "");
  for (let next = ""; next !== rest; ) {
    next = rest;
    rest = rest.replace(ASSIGN, "").replace(WRAP, "");
  }
  if (/[;&]|\|\|/.test(rest.replace(/&>>?|\d?>&\d?/g, ""))) return;
  const word = /^[\w./~+@:\\-]+(?=\s|\||$)/.exec(rest)?.[0];
  const name = word
    ?.split(/[\\/]/)
    .at(-1)
    ?.replace(/\.exe$/i, "");
  return name && /^[A-Za-z][\w.+-]{0,23}$/.test(name) && !WORDS.has(name)
    ? name
    : undefined;
}

export function createCommandTracker(
  setRunningPrograms: (programs: ReadonlyMap<number, string>) => void,
) {
  const runs = new Map<number, Run>();
  let checks: ReturnType<typeof setInterval> | undefined;

  const publish = () => {
    const shown = [...runs].filter(([, run]) => run.shown);
    setRunningPrograms(
      new Map(shown.map(([leaf, { program }]) => [leaf, program])),
    );
    if (shown.length) checks ??= setInterval(check, CHECK_MS);
    else {
      clearInterval(checks);
      checks = undefined;
    }
  };

  const drop = (leafId: number, run = runs.get(leafId)) => {
    if (!run || runs.get(leafId) !== run) return;
    clearTimeout(run.timer);
    runs.delete(leafId);
    if (run.shown) publish();
  };

  // A pane off screen gets no shell events, so its program could end unnoticed.
  function check() {
    if (document.hidden) return;
    for (const [leafId, run] of runs)
      if (run.shown && run.hidden())
        void run.alive().then(
          (alive) => !alive && drop(leafId, run),
          () => drop(leafId, run),
        );
  }

  function commandStarted(
    leafId: number,
    command: string | undefined,
    pane: Pick<Run, "hidden" | "alive">,
  ) {
    drop(leafId);
    const program = programOf(command ?? "");
    if (!program) return;
    const run: Run = { program, ...pane };
    runs.set(leafId, run);
    // Short commands never reach a tab, or its name would flicker.
    run.timer = setTimeout(
      () =>
        void run.alive().then(
          (alive) => {
            if (!alive) return drop(leafId, run);
            if (runs.get(leafId) !== run) return;
            run.shown = true;
            publish();
          },
          () => drop(leafId, run),
        ),
      SHOW_MS,
    );
  }

  return { commandStarted, commandEnded: (id: number) => drop(id) };
}
