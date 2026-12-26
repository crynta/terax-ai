import { commands, type Returned_Serialize } from "@/core/commands";
import { quotePathArg, shellDialect } from "@/core/shellQuote";
import { ghosttyPtyIdForLeaf } from "@/features/terminal/ghostty/ghosttySession";
import { Button } from "@/ui/button";
import { createEffect, createSignal, onCleanup, Show } from "solid-js";

const SHELL_START_MS = 3000;
const AGENT_START_MS = 10_000;
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));

const states: Record<Returned_Serialize["state"], (agent: string) => string> = {
  ended: (agent) => `${agent} ended when Terax closed.`,
  running: (agent) => `${agent} is still running in the background.`,
  elsewhere: (agent) => `${agent} is still running outside this terminal.`,
  folderGone: (agent) => `${agent} cannot continue. Its folder is gone.`,
  missing: (agent) => `Terax cannot find this ${agent} session any more.`,
  notVerified: (agent) =>
    `Terax cannot tell right now if ${agent} is still running.`,
};

async function commandLine(
  leafId: number,
  { argv, cwd }: Returned_Serialize,
  here?: string | null,
) {
  const pty = ghosttyPtyIdForLeaf(leafId);
  if (pty === null) return;
  const dialect = shellDialect(await commands.ptySessionShell(pty));
  if (!dialect || ghosttyPtyIdForLeaf(leafId) !== pty) return;
  const run = argv.map((arg) => quotePathArg(arg, dialect)).join(" ");
  const go = `cd${dialect === "cmd" ? " /d" : ""} ${quotePathArg(cwd, dialect)}`;
  const line =
    here === cwd
      ? run
      : `${go}${dialect === "powershell" ? "; " : " && "}${run}`;
  // Clear what is typed there already. Ctrl-Y brings it back.
  return `${dialect === "posix" ? "\x15" : ""}${line}\r`;
}

/** One line about the agent that ran in this pane when Terax closed. */
export default function ReturnedAgent(props: {
  leafId: number;
  session: string;
  /** Continue was already pressed, in the Agents list. */
  wanted: boolean;
  cwd?: string | null;
  write(data: string): Promise<boolean>;
  focus(): void;
}) {
  const [agent, setAgent] = createSignal<Returned_Serialize | null>(null);
  const [busy, setBusy] = createSignal(false);
  const [failure, setFailure] = createSignal("");
  let disposed = false;
  let recheck: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => {
    disposed = true;
    clearTimeout(recheck);
  });

  const look = async () => {
    const found = await commands
      .agentReturned(props.leafId)
      .catch((): Returned_Serialize => {
        const [provider] = props.session.split(":");
        return {
          provider,
          name: null,
          state: "notVerified",
          argv: [],
          cwd: "",
        };
      });
    if (!disposed) setAgent(found);
    return found;
  };

  const press = async () => {
    if (busy()) return;
    setBusy(true);
    setFailure("");
    try {
      // It may have started somewhere else since this line appeared.
      const found = await look();
      if (disposed || !found?.argv.length) return;
      const until = Date.now() + SHELL_START_MS;
      let sent = false;
      do {
        const line = await commandLine(props.leafId, found, props.cwd);
        sent = !disposed && !!line && (await props.write(line));
        if (sent || disposed) break;
        await wait(200);
      } while (Date.now() < until);
      if (disposed) return;
      if (!sent) await commands.agentReturnedOpen(props.leafId);
      else props.focus();
      setAgent(null);
      // The line goes for good once the agent reports. If it never started,
      // it is still there to continue.
      clearTimeout(recheck);
      recheck = setTimeout(() => {
        void look().then((now) => {
          if (!disposed && now?.state !== "ended") setAgent(null);
        });
      }, AGENT_START_MS);
    } catch {
      if (!disposed) setFailure("That did not work. Try again.");
    } finally {
      if (!disposed) setBusy(false);
    }
  };

  createEffect(
    () => [props.session, props.wanted] as const,
    ([session, wanted], last) => {
      if (wanted) void press();
      else if (session !== last?.[0]) void look();
    },
  );

  const name = () => (agent()?.provider === "codex" ? "Codex" : "Claude");
  return (
    <Show when={agent()}>
      {(agent) => (
        <div class="absolute inset-x-2 bottom-2 z-10 flex flex-wrap items-center gap-x-3 gap-y-1 rounded-lg border bg-popover px-3 py-2 text-xs text-popover-foreground">
          <p role="status" class="min-w-0 flex-1 basis-40">
            <Show when={agent().name}>
              {(title) => (
                <strong class="block truncate font-medium" title={title()}>
                  {title()}
                </strong>
              )}
            </Show>
            <span class="text-muted-foreground">
              {failure() || states[agent().state](name())}
            </span>
          </p>
          <div class="ml-auto flex gap-1">
            <Button
              variant="ghost"
              size="xs"
              onClick={() => {
                setAgent(null);
                void commands
                  .agentReturnedForget(props.leafId)
                  .catch(console.error);
                props.focus();
              }}
            >
              Dismiss
            </Button>
            <Button
              size="xs"
              disabled={busy()}
              onClick={() => void (agent().argv.length ? press() : look())}
            >
              {!agent().argv.length
                ? "Check again"
                : agent().state === "running"
                  ? "Show it here"
                  : "Continue"}
            </Button>
          </div>
        </div>
      )}
    </Show>
  );
}
