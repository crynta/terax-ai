import "@/features/agents/mark.css";
import { AgentMark } from "@/features/header/AgentMark";
import { Button } from "@/ui/button";
import { FolderIcon } from "@/ui/FileIcon";
import { Spinner } from "@/ui/spinner";
import { createSignal, For, Show } from "solid-js";

type Session = {
  agent: "claude" | "codex";
  name: string;
  note: string;
  age: string;
  busy?: boolean;
  /** Began in another app, so it is taken over first. */
  away?: boolean;
  says: string[];
};

const PROJECTS: { name: string; sessions: Session[] }[] = [
  {
    name: "harbor",
    sessions: [
      {
        agent: "claude",
        name: "Rework the address book",
        note: "feat/address-book",
        age: "6m",
        busy: true,
        says: [
          "Read AddressBook.tsx",
          "Edited AddressBook.tsx",
          "Edited useAddress.ts",
          "18 of 18 tests pass",
        ],
      },
      {
        agent: "codex",
        name: "Trace the failed renewals",
        note: "main",
        age: "1h",
        says: [
          "Read schedule.ts",
          "The job starts before the new rates are in.",
          "Moved it one hour later and added a test.",
        ],
      },
    ],
  },
  {
    name: "lantern",
    sessions: [
      {
        agent: "claude",
        name: "Plan the migration",
        note: "Claude app",
        age: "2d",
        away: true,
        says: [
          "Three steps, the first one without downtime.",
          "Shall I begin?",
        ],
      },
    ],
  },
];

/** The list of all sessions. A click opens one, wherever it began. */
export function SessionsScene() {
  const [open, setOpen] = createSignal(PROJECTS[0].sessions[0]);
  const [taken, setTaken] = createSignal(false);
  const waits = () => open().away && !taken();
  return (
    <div class="wl-split">
      <div class="wl-list">
        <For each={PROJECTS}>
          {(project) => (
            <section aria-label={project.name}>
              <h3>
                <FolderIcon name={project.name} />
                {project.name}
              </h3>
              <For each={project.sessions}>
                {(session) => (
                  <button
                    type="button"
                    aria-pressed={open() === session ? "true" : "false"}
                    onClick={() => setOpen(session)}
                  >
                    <span class="agent-mark" data-agent={session.agent}>
                      <AgentMark agent={session.agent} size={15} />
                    </span>
                    <span class="wl-session-text">
                      <b>{session.name}</b>
                      <small>
                        {session.away && taken() ? "main" : session.note}
                      </small>
                    </span>
                    <Show
                      when={session.busy}
                      fallback={<span class="wl-done">{session.age}</span>}
                    >
                      <Spinner class="size-3.5 text-muted-foreground" />
                    </Show>
                  </button>
                )}
              </For>
            </section>
          )}
        </For>
      </div>
      <Show when={open()} keyed>
        {(session) => (
          <div class="wl-talk">
            <For each={session.says}>
              {(line, index) => (
                <p style={`--at:${index()}`} data-agent={session.agent}>
                  {line}
                </p>
              )}
            </For>
            <Show when={session.busy}>
              <p class="wl-busy">
                <Spinner class="size-3" />
                Working
              </p>
            </Show>
            <span class="wl-gap" />
            <Show
              when={waits()}
              fallback={
                <div class="wl-prompt">
                  <i>{session.agent === "claude" ? "❯" : "›"}</i>
                  <u />
                </div>
              }
            >
              <Button size="sm" onClick={() => setTaken(true)}>
                Continue here
              </Button>
            </Show>
          </div>
        )}
      </Show>
    </div>
  );
}
