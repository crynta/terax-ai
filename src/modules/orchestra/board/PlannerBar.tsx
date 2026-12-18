import {
  Add01Icon,
  Cancel01Icon,
  PlayIcon,
  SparklesIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { cn } from "@/lib/utils";
import {
  AGENT_LAUNCHERS,
  type AgentLauncherId,
  validateAgentLaunchCommand,
} from "@/modules/agents/lib/launcher";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  parseSupervisorFiles,
  SUPERVISOR_AGENTS,
  type SupervisorAgent,
  supervisorLaunchCommand,
} from "../lib/protocol";
import { markSupervised } from "../lib/supervised";
import {
  createParams,
  type Draft,
  draftProblem,
  newDraft,
  PLANNERS,
  type Planner,
  parsePlan,
} from "./lib/drafts";
import {
  type AgentCatalog,
  CUSTOM_MODEL,
  isInstalled,
  modelChoice,
  modelsFor,
  useAgentCatalog,
} from "./lib/catalog";
import { useBoard, useBoardStore } from "./store";

const SELECT =
  "h-7 rounded-md border border-border/60 bg-input/40 px-1.5 text-xs text-foreground outline-none focus-visible:border-ring";
const FIELD =
  "w-full rounded-md border border-border/60 bg-input/40 px-2 py-1.5 text-xs text-foreground outline-none placeholder:text-muted-foreground focus-visible:border-ring";

function label(id: AgentLauncherId): string {
  return AGENT_LAUNCHERS.find((entry) => entry.id === id)?.label ?? id;
}

type Props = {
  run: string;
  cwd: string;
  /** The Console tile, where the supervisor agent runs. */
  consoleLeaf: number;
  writeToLeaf: (leafId: number, text: string) => boolean;
  whenLeafReady: (leafId: number) => Promise<void>;
};

export function PlannerBar({
  run,
  cwd,
  consoleLeaf,
  writeToLeaf,
  whenLeafReady,
}: Props) {
  const board = useBoard(run);
  const update = useBoardStore((state) => state.update);
  const [starting, setStarting] = useState(false);
  const catalog = useAgentCatalog();

  const setDraft = (id: number, patch: Partial<Draft>) =>
    update(run, (b) => ({
      drafts: b.drafts.map((d) => (d.id === id ? { ...d, ...patch } : d)),
    }));

  const plan = async () => {
    const job = board.job.trim();
    if (!job || board.planning) return;
    update(run, { planning: true });
    try {
      const planned = parsePlan(
        await invoke("orchestra_plan", { cwd, agent: board.planner, job }),
      );
      update(run, (b) => ({
        drafts: [
          ...b.drafts,
          ...planned.map((task) => newDraft(b.planner, task)),
        ],
      }));
    } catch (error) {
      toast.error(`${label(board.planner)} could not plan: ${String(error)}`);
    } finally {
      update(run, { planning: false });
    }
  };

  const problems = new Map(
    board.drafts.map((draft) => [draft.id, draftProblem(draft)]),
  );
  const ready =
    board.drafts.length > 0 && [...problems.values()].every((p) => !p);

  const supervisor: SupervisorAgent = board.supervisor ?? board.planner;

  const startSupervisor = async () => {
    const launch = validateAgentLaunchCommand(
      usePreferencesStore.getState().agentLaunchCommands[supervisor],
    );
    if (!launch.ok) {
      toast.error(
        `The ${label(supervisor)} supervisor cannot start: ${launch.error}`,
      );
      return;
    }
    const job =
      board.job.trim() ||
      board.drafts
        .map((d) => `- ${d.title || d.brief.slice(0, 80)}`)
        .join("\n");
    const files = parseSupervisorFiles(
      await invoke("orchestra_supervise", {
        run,
        paneId: consoleLeaf,
        job: job.slice(0, 7000),
      }),
    );
    await whenLeafReady(consoleLeaf);
    if (
      !writeToLeaf(
        consoleLeaf,
        `${supervisorLaunchCommand(supervisor, launch.command, files)}\r`,
      )
    ) {
      throw new Error("the Console terminal is closed");
    }
    markSupervised(run);
    update(run, { supervising: true });
  };

  const start = async () => {
    if (!ready || starting) return;
    setStarting(true);
    try {
      await invoke("orchestra_board_open", {
        cwd,
        check: board.check.trim() || null,
      });
      for (const draft of board.drafts) {
        await invoke("orchestra_board_create", {
          run,
          params: createParams(draft),
        });
        update(run, (b) => ({
          drafts: b.drafts.filter((d) => d.id !== draft.id),
        }));
      }
      if (board.supervise && !board.supervising) await startSupervisor();
      update(run, { job: "" });
    } catch (error) {
      toast.error(`Could not start the task: ${String(error)}`);
    } finally {
      setStarting(false);
    }
  };

  return (
    <div className="flex shrink-0 flex-col gap-2 border-b border-border/60 px-3 py-2">
      <div className="flex items-start gap-2">
        <textarea
          value={board.job}
          onChange={(event) => update(run, { job: event.target.value })}
          onKeyDown={(event) => {
            if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
              event.preventDefault();
              void plan();
            }
          }}
          rows={1}
          maxLength={8000}
          placeholder="Describe the job. A planner agent splits it into tasks you can edit."
          className={cn(
            FIELD,
            "field-sizing-content max-h-32 min-h-8 flex-1 resize-none",
          )}
        />
        <select
          aria-label="Planner agent"
          value={board.planner}
          onChange={(event) =>
            update(run, { planner: event.target.value as Planner })
          }
          className={SELECT}
        >
          {PLANNERS.map((id) => (
            <option key={id} value={id}>
              Plan with {label(id)}
            </option>
          ))}
        </select>
        <Button
          size="sm"
          variant="secondary"
          className="h-7 gap-1.5 text-xs"
          disabled={!board.job.trim() || board.planning}
          onClick={() => void plan()}
        >
          {board.planning ? (
            <Spinner className="size-3.5" />
          ) : (
            <HugeiconsIcon icon={SparklesIcon} size={14} strokeWidth={1.75} />
          )}
          {board.planning ? "Planning" : "Plan"}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          className="h-7 gap-1.5 text-xs"
          onClick={() =>
            update(run, (b) => ({ drafts: [...b.drafts, newDraft(b.planner)] }))
          }
        >
          <HugeiconsIcon icon={Add01Icon} size={14} strokeWidth={1.75} />
          Task
        </Button>
      </div>

      {board.planning ? (
        <p className="text-[11px] text-muted-foreground">
          {label(board.planner)} is reading the repository in read-only mode.
          This can take a minute.
        </p>
      ) : null}

      {board.drafts.length > 0 ? (
        <>
          <div className="flex gap-2 overflow-x-auto pb-1">
            {board.drafts.map((draft) => (
              <DraftCard
                key={draft.id}
                draft={draft}
                problem={problems.get(draft.id) ?? null}
                onChange={(patch) => setDraft(draft.id, patch)}
                catalog={catalog}
                onRemove={() =>
                  update(run, (b) => ({
                    drafts: b.drafts.filter((d) => d.id !== draft.id),
                  }))
                }
              />
            ))}
          </div>
          <div className="flex items-center gap-2">
            <Input
              value={board.check}
              onChange={(event) => update(run, { check: event.target.value })}
              maxLength={1024}
              placeholder="Check after each task, for example pnpm test (optional)"
              className="h-7 flex-1 rounded-md text-xs md:text-xs"
            />
            <label
              className="flex shrink-0 items-center gap-1.5 text-xs text-muted-foreground"
              title="A supervisor agent answers the workers' questions, waits for every task, merges all the work into one branch and resolves conflicts, so you are not asked."
            >
              <input
                type="checkbox"
                checked={board.supervise || board.supervising}
                disabled={board.supervising}
                onChange={(event) =>
                  update(run, { supervise: event.target.checked })
                }
              />
              Supervisor
            </label>
            <select
              aria-label="Supervisor agent"
              value={supervisor}
              disabled={board.supervising || !board.supervise}
              onChange={(event) =>
                update(run, {
                  supervisor: event.target.value as SupervisorAgent,
                })
              }
              className={SELECT}
            >
              {SUPERVISOR_AGENTS.map((id) => (
                <option key={id} value={id}>
                  {label(id)}
                </option>
              ))}
            </select>
            <Button
              size="sm"
              className="h-7 gap-1.5 text-xs"
              disabled={!ready || starting}
              title={ready ? undefined : "Every card needs a description"}
              onClick={() => void start()}
            >
              {starting ? (
                <Spinner className="size-3.5" />
              ) : (
                <HugeiconsIcon icon={PlayIcon} size={14} strokeWidth={1.75} />
              )}
              Start {board.drafts.length}
            </Button>
          </div>
        </>
      ) : null}
    </div>
  );
}

function DraftCard({
  draft,
  problem,
  onChange,
  onRemove,
  catalog,
}: {
  draft: Draft;
  problem: string | null;
  onChange: (patch: Partial<Draft>) => void;
  onRemove: () => void;
  catalog: AgentCatalog[];
}) {
  const models = modelsFor(catalog, draft.agent);
  const [custom, setCustom] = useState(false);
  const choice = custom ? CUSTOM_MODEL : modelChoice(models, draft.model);
  return (
    <div className="flex w-72 shrink-0 flex-col gap-1.5 rounded-lg border border-border/60 bg-card p-2">
      <div className="flex items-center gap-1">
        <input
          value={draft.title}
          onChange={(event) => onChange({ title: event.target.value })}
          maxLength={120}
          placeholder="Title"
          className={cn(
            FIELD,
            "border-transparent bg-transparent px-1 font-medium",
          )}
        />
        <button
          type="button"
          aria-label="Remove task"
          onClick={onRemove}
          className="rounded p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
        >
          <HugeiconsIcon icon={Cancel01Icon} size={12} strokeWidth={2} />
        </button>
      </div>
      <textarea
        value={draft.brief}
        onChange={(event) => onChange({ brief: event.target.value })}
        rows={4}
        placeholder="What should this agent do, and how should it verify it?"
        className={cn(FIELD, "resize-none")}
      />
      <div className="flex items-center gap-1.5">
        <select
          aria-label="Agent"
          value={draft.agent}
          onChange={(event) => {
            setCustom(false);
            onChange({
              agent: event.target.value as AgentLauncherId,
              model: "",
            });
          }}
          className={cn(SELECT, "shrink-0")}
        >
          {AGENT_LAUNCHERS.map((launcher) => (
            <option key={launcher.id} value={launcher.id}>
              {launcher.label}
              {isInstalled(catalog, launcher.id) ? "" : " (not found)"}
            </option>
          ))}
        </select>
        <select
          aria-label="Model"
          value={choice}
          onChange={(event) => {
            const picked = event.target.value;
            setCustom(picked === CUSTOM_MODEL);
            onChange({ model: picked === CUSTOM_MODEL ? "" : picked });
          }}
          className={cn(SELECT, "min-w-0 flex-1")}
        >
          <option value="">Default model</option>
          {models.map((model) => (
            <option key={model.id} value={model.id} title={model.note}>
              {model.label}
            </option>
          ))}
          <option value={CUSTOM_MODEL}>Custom...</option>
        </select>
      </div>
      {choice === CUSTOM_MODEL ? (
        <input
          value={draft.model}
          onChange={(event) => onChange({ model: event.target.value })}
          maxLength={64}
          placeholder="Model name, exactly as the agent expects"
          className={cn(FIELD, "h-7 py-0")}
        />
      ) : null}
      {problem && (draft.brief || draft.title) ? (
        <p className="text-[11px] text-destructive">{problem}</p>
      ) : null}
    </div>
  );
}
