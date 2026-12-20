import {
  type AgentProfile as Agent,
  type AgentProfileIcon as AgentIconId,
  type AssistantLibraryEdit,
  type AssistantLibrarySnapshot,
  commands,
  type PromptSnippet as Snippet,
} from "@/core/settingsBindings";
import { useTopic } from "@/core/state";
import { cn } from "@/core/utils";
import {
  BUILTIN_AGENTS,
  isValidHandle,
  newAgentId,
  newSnippetId,
  normalizeHandle,
} from "@/features/chat";
import { Button } from "@/ui/button";
import { Dialog } from "@/ui/dialog";
import { Icon } from "@/ui/Icon";
import { Input } from "@/ui/input";
import { Textarea } from "@/ui/textarea";
import {
  AbsoluteIcon,
  Add01Icon,
  CheckmarkCircle02Icon,
  CodeIcon,
  Delete02Icon,
  Edit02Icon,
  PaintBrush04Icon,
  PencilEdit02Icon,
  ShieldUserIcon,
  SparklesIcon,
} from "@hugeicons/core-free-icons";
import { listen } from "@tauri-apps/api/event";
import {
  createEffect,
  createSignal,
  type Element,
  For,
  flush,
  onCleanup,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import { describeError, SectionHeader, useSettings } from "./form";

const AGENT_ICONS = {
  coder: CodeIcon,
  architect: AbsoluteIcon,
  reviewer: PencilEdit02Icon,
  security: ShieldUserIcon,
  designer: PaintBrush04Icon,
  spark: SparklesIcon,
};
const ICON_OPTIONS: AgentIconId[] = [
  "coder",
  "architect",
  "reviewer",
  "security",
  "designer",
  "spark",
];

export function AgentsSection() {
  const form = useSettings();
  const topic = useTopic("settings:assistant-library") as {
    readonly value?: AssistantLibrarySnapshot;
  };
  const customAgents = () => topic.value?.profiles ?? [];
  const snippets = () => topic.value?.snippets ?? [];
  const change = (edit: AssistantLibraryEdit) =>
    commands.settingsAssistantLibrary(edit);
  onSettled(() => {
    let active = true;
    const refresh = () => {
      if (active) form.submit(() => commands.settingsAssistantLibrary(null));
    };
    // Refresh when another window changes the assistant library.
    const listeners = [
      "terax://ai-agents-changed",
      "terax://ai-snippets-changed",
    ].map((event) => listen(event, refresh));
    form.submit(async () => {
      await Promise.all(listeners);
      if (active) await commands.settingsAssistantLibrary(null);
    });
    return () => {
      active = false;
      for (const listener of listeners)
        void listener.then((stop) => stop()).catch(console.error);
    };
  });
  const [editingAgent, setEditingAgent] = createSignal<Agent | null>(null);
  const [editingSnippet, setEditingSnippet] = createSignal<Snippet | null>(
    null,
  );
  return (
    <div class="flex flex-col gap-7">
      <SectionHeader
        title="Agents"
        description="Personas and snippets the AI uses. Switch agents from the input bar."
      />

      <CustomInstructionsBlock value={form.prefs.customInstructions} />

      <section class="flex flex-col gap-2">
        <div class="flex items-center justify-between">
          <Label>Agents</Label>
          <Button
            size="sm"
            variant="outline"
            class="h-7 gap-1.5 px-2 text-[11px]"
            onClick={() =>
              setEditingAgent({
                id: newAgentId(),
                name: "New agent",
                description: "",
                instructions: "",
                icon: "spark",
                builtIn: false,
              })
            }
          >
            <Icon icon={Add01Icon} size={12} strokeWidth={1.75} />
            New agent
          </Button>
        </div>
        <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <For each={[...BUILTIN_AGENTS, ...customAgents()]}>
            {(a) => (
              <AgentCard
                agent={a}
                active={a.id === topic.value?.activeId}
                onActivate={() =>
                  form.submit(() =>
                    change({ kind: "selectProfile", value: a.id }),
                  )
                }
                onEdit={a.builtIn ? null : () => setEditingAgent(a)}
                onDelete={
                  a.builtIn
                    ? null
                    : () =>
                        form.submit(() =>
                          change({ kind: "deleteProfile", value: a.id }),
                        )
                }
              />
            )}
          </For>
        </div>
      </section>

      <section class="flex flex-col gap-2">
        <div class="flex items-center justify-between">
          <div class="flex flex-col">
            <Label>Snippets</Label>
            <span class="text-[10.5px] text-muted-foreground">
              Reusable instructions you can drop into any prompt with{" "}
              <code class="rounded bg-muted/50 px-1 font-mono">#handle</code>.
            </span>
          </div>
          <Button
            size="sm"
            variant="outline"
            class="h-7 gap-1.5 px-2 text-[11px]"
            onClick={() =>
              setEditingSnippet({
                id: newSnippetId(),
                handle: "",
                name: "",
                description: "",
                content: "",
              })
            }
          >
            <Icon icon={Add01Icon} size={12} strokeWidth={1.75} />
            New snippet
          </Button>
        </div>

        {snippets().length === 0 ? (
          <div class="rounded-lg border border-dashed border-border/60 bg-card/30 px-4 py-6 text-center text-[11px] text-muted-foreground">
            No snippets yet. Create one and insert it with{" "}
            <code class="font-mono">#handle</code> in the AI input.
          </div>
        ) : (
          <ul class="flex flex-col gap-1.5">
            <For each={snippets()}>
              {(s) => (
                <li class="flex items-center gap-2 rounded-lg border border-border/60 bg-card/60 px-3 py-2">
                  <code class="rounded bg-muted/50 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground">
                    #{s.handle}
                  </code>
                  <div class="flex min-w-0 flex-1 flex-col">
                    <span class="truncate text-[12px] font-medium">
                      {s.name}
                    </span>
                    {s.description ? (
                      <span class="truncate text-[10.5px] text-muted-foreground">
                        {s.description}
                      </span>
                    ) : null}
                  </div>
                  <Button
                    size="icon"
                    variant="ghost"
                    class="size-7"
                    onClick={() => setEditingSnippet(s)}
                    title="Edit"
                  >
                    <Icon icon={Edit02Icon} size={12} strokeWidth={1.75} />
                  </Button>
                  <Button
                    size="icon"
                    variant="ghost"
                    class="size-7 text-muted-foreground hover:text-destructive"
                    onClick={() =>
                      form.submit(() =>
                        change({ kind: "deleteSnippet", value: s.id }),
                      )
                    }
                    title="Delete"
                  >
                    <Icon icon={Delete02Icon} size={12} strokeWidth={1.75} />
                  </Button>
                </li>
              )}
            </For>
          </ul>
        )}
      </section>

      <Show when={editingAgent()} keyed>
        {(agent) => (
          <AgentEditorDialog
            agent={agent}
            existing={customAgents()}
            onClose={() =>
              setEditingAgent((current) => (current === agent ? null : current))
            }
            onSave={(a) => change({ kind: "saveProfile", value: a })}
          />
        )}
      </Show>
      <Show when={editingSnippet()} keyed>
        {(snippet) => (
          <SnippetEditorDialog
            snippet={snippet}
            existing={snippets()}
            onClose={() =>
              setEditingSnippet((current) =>
                current === snippet ? null : current,
              )
            }
            onSave={(s) => change({ kind: "saveSnippet", value: s })}
          />
        )}
      </Show>
    </div>
  );
}

function AgentCard(props: {
  agent: Agent;
  active: boolean;
  onActivate: () => void;
  onEdit: (() => void) | null;
  onDelete: (() => void) | null;
}) {
  const icon = () => AGENT_ICONS[props.agent.icon] ?? SparklesIcon;
  return (
    <div
      class={cn(
        "group relative flex flex-col gap-1.5 rounded-lg border bg-card/60 px-3 py-2.5 transition-colors",
        props.active
          ? "border-foreground/30 ring-1 ring-foreground/10"
          : "border-border/60 hover:border-border",
      )}
    >
      <div class="flex items-start gap-2">
        <div class="flex size-7 shrink-0 items-center justify-center rounded-md bg-muted/40">
          <Icon icon={icon()} size={14} strokeWidth={1.5} />
        </div>
        <div class="flex min-w-0 flex-1 flex-col">
          <span class="flex items-center gap-1.5 text-[12.5px] font-medium">
            {props.agent.name}
            {props.agent.builtIn ? (
              <span class="rounded bg-muted/50 px-1 py-0.5 text-[9px] tracking-wide text-muted-foreground uppercase">
                Built-in
              </span>
            ) : null}
          </span>
          <span class="line-clamp-2 text-[10.5px] leading-relaxed text-muted-foreground">
            {props.agent.description}
          </span>
        </div>
      </div>
      <div class="mt-0.5 flex items-center justify-between gap-1">
        <Button
          size="sm"
          variant={props.active ? "default" : "outline"}
          onClick={props.onActivate}
          class="h-6 gap-1 px-2 text-[10.5px]"
        >
          {props.active ? (
            <>
              <Icon icon={CheckmarkCircle02Icon} size={10} strokeWidth={2} />
              Active
            </>
          ) : (
            "Use agent"
          )}
        </Button>
        <div class="flex gap-0.5 opacity-0 transition-opacity group-hover:opacity-100">
          {props.onEdit ? (
            <Button
              size="icon"
              variant="ghost"
              class="size-6"
              onClick={() => props.onEdit?.()}
              title="Edit"
            >
              <Icon icon={Edit02Icon} size={11} strokeWidth={1.75} />
            </Button>
          ) : null}
          {props.onDelete ? (
            <Button
              size="icon"
              variant="ghost"
              class="size-6 text-muted-foreground hover:text-destructive"
              onClick={() => props.onDelete?.()}
              title="Delete"
            >
              <Icon icon={Delete02Icon} size={11} strokeWidth={1.75} />
            </Button>
          ) : null}
        </div>
      </div>
    </div>
  );
}

function AgentEditorDialog(props: {
  agent: Agent;
  existing: Agent[];
  onClose: () => void;
  onSave: (a: Agent) => Promise<unknown>;
}) {
  const [draft, setDraft] = createSignal<Agent>(
    untrack(() => ({ ...props.agent })),
  );

  const edit = <K extends keyof Agent>(field: K, value: Agent[K]) =>
    setDraft((current) => ({ ...current, [field]: value }));

  const isNew = () => !props.existing.some((a) => a.id === draft().id);
  const canSave = () =>
    draft().name.trim().length > 0 && draft().instructions.trim().length > 0;

  return (
    <Dialog
      class="sm:max-w-lg"
      onDismiss={props.onClose}
      title={isNew() ? "New agent" : "Edit agent"}
    >
      <div class="-mx-2 max-h-[calc(100vh-14rem)] overflow-y-auto px-2 flex flex-col gap-3">
        <div class="flex gap-2">
          <div class="flex flex-col gap-1">
            <Label>Icon</Label>
            <div class="flex flex-wrap gap-1">
              {ICON_OPTIONS.map((id) => {
                const optionIcon = AGENT_ICONS[id] ?? SparklesIcon;
                const active = () => draft().icon === id;
                return (
                  <button
                    type="button"
                    aria-label={id}
                    aria-pressed={active() ? "true" : "false"}
                    onClick={() => edit("icon", id)}
                    class={cn(
                      "flex size-7 items-center justify-center rounded-md border transition-colors",
                      active()
                        ? "border-foreground/40 bg-accent"
                        : "border-border/60 hover:bg-accent/40",
                    )}
                  >
                    <Icon icon={optionIcon} size={13} strokeWidth={1.75} />
                  </button>
                );
              })}
            </div>
          </div>
          <div class="flex flex-1 flex-col gap-1">
            <Label>Name</Label>
            <Input
              aria-label="Name"
              value={draft().name}
              onInput={(e) => edit("name", e.currentTarget.value)}
              class="h-8 text-[12px]"
              placeholder="e.g. Test Engineer"
            />
          </div>
        </div>
        <div class="flex flex-col gap-1">
          <Label>Description</Label>
          <Input
            aria-label="Description"
            value={draft().description}
            onInput={(e) => edit("description", e.currentTarget.value)}
            placeholder="One line — shown in the agent picker"
            class="h-8 text-[12px]"
          />
        </div>
        <div class="flex flex-col gap-1">
          <Label>Instructions</Label>
          <Textarea
            aria-label="Instructions"
            value={draft().instructions}
            onInput={(e) => edit("instructions", e.currentTarget.value)}
            placeholder="Persona & rules. Appended to Terax's core system prompt."
            class="min-h-40 resize-y text-[12px] leading-relaxed"
          />
        </div>
      </div>
      <EditorActions
        canSave={canSave()}
        draft={draft()}
        onSave={props.onSave}
        onClose={props.onClose}
      />
    </Dialog>
  );
}

function SnippetEditorDialog(props: {
  snippet: Snippet;
  existing: Snippet[];
  onClose: () => void;
  onSave: (s: Snippet) => Promise<unknown>;
}) {
  const [draft, setDraft] = createSignal<Snippet>(
    untrack(() => ({ ...props.snippet })),
  );

  // Keep the user's separators in the field while typing. The draft always
  // holds the normalized handle for duplicate checks and saves.
  const edit = (field: keyof Snippet, value: string) =>
    setDraft((current) => ({ ...current, [field]: value }));
  const handleErr = () =>
    !draft().handle
      ? "Required."
      : !isValidHandle(draft().handle)
        ? "Lowercase letters, digits, and dashes only."
        : props.existing.some(
              (s) => s.id !== draft().id && s.handle === draft().handle,
            )
          ? "Already in use."
          : null;
  const canSave = () =>
    !handleErr() &&
    draft().name.trim().length > 0 &&
    draft().content.trim().length > 0;

  return (
    <Dialog
      class="sm:max-w-lg"
      onDismiss={props.onClose}
      title={
        props.existing.some((s) => s.id === draft().id)
          ? "Edit snippet"
          : "New snippet"
      }
    >
      <div class="-mx-2 max-h-[calc(100vh-14rem)] overflow-y-auto px-2 flex flex-col gap-3">
        <div class="flex gap-2">
          <div class="flex w-32 flex-col gap-1">
            <Label>Handle</Label>
            <div class="relative">
              <span class="absolute top-1/2 left-2 -translate-y-1/2 font-mono text-[11.5px] text-muted-foreground">
                #
              </span>
              <Input
                aria-label="Handle"
                defaultValue={props.snippet.handle}
                onBlur={(e) => {
                  // The last input can still be queued when focus moves.
                  e.currentTarget.value = normalizeHandle(
                    e.currentTarget.value,
                  );
                }}
                onInput={(e) =>
                  edit("handle", normalizeHandle(e.currentTarget.value))
                }
                placeholder="review"
                class="h-8 pl-5 font-mono text-[11.5px]"
              />
            </div>
            {handleErr() ? (
              <span class="text-[10px] text-destructive">{handleErr()}</span>
            ) : null}
          </div>
          <div class="flex flex-1 flex-col gap-1">
            <Label>Name</Label>
            <Input
              aria-label="Name"
              value={draft().name}
              onInput={(e) => edit("name", e.currentTarget.value)}
              placeholder="e.g. Pre-merge review checklist"
              class="h-8 text-[12px]"
            />
          </div>
        </div>
        <div class="flex flex-col gap-1">
          <Label>Description</Label>
          <Input
            aria-label="Description"
            value={draft().description}
            onInput={(e) => edit("description", e.currentTarget.value)}
            placeholder="One line — shown in the # picker"
            class="h-8 text-[12px]"
          />
        </div>
        <div class="flex flex-col gap-1">
          <Label>Content</Label>
          <Textarea
            aria-label="Content"
            value={draft().content}
            onInput={(e) => edit("content", e.currentTarget.value)}
            placeholder="Inserted into the prompt as a <snippet> block when you use #handle."
            class="min-h-40 resize-y font-mono text-[11.5px] leading-relaxed"
          />
        </div>
      </div>
      <EditorActions
        canSave={canSave()}
        draft={draft()}
        onSave={props.onSave}
        onClose={props.onClose}
      />
    </Dialog>
  );
}

function EditorActions<T>(props: {
  canSave: boolean;
  draft: T;
  onSave: (draft: T) => Promise<unknown>;
  onClose: () => void;
}) {
  let active = true;
  onCleanup(() => {
    active = false;
  });
  const [saving, setSaving] = createSignal(false);
  const [error, setError] = createSignal("");
  async function save() {
    // Commit any edits and a previous Save click from the same event batch.
    flush();
    if (!active || !props.canSave || saving()) return;
    const submitted = props.draft;
    setSaving(true);
    setError("");
    try {
      await props.onSave(submitted);
      // A newer edit can still be queued when the save resolves.
      flush();
      if (active && props.draft === submitted) props.onClose();
    } catch (err) {
      setError(describeError(err));
    } finally {
      setSaving(false);
    }
  }
  return (
    <>
      <Show when={error()}>
        <p role="alert" class="text-[11px] text-destructive">
          {error()}
        </p>
      </Show>
      <div class="flex justify-end gap-2">
        <Button variant="ghost" size="sm" onClick={props.onClose}>
          Cancel
        </Button>
        <Button
          size="sm"
          disabled={!props.canSave || saving()}
          onClick={() => void save()}
        >
          Save
        </Button>
      </div>
    </>
  );
}

function CustomInstructionsBlock(props: { value: string }) {
  const form = useSettings();
  const [draft, setDraft] = createSignal<{
    value: string;
    revision?: number;
  }>();
  const [saving, setSaving] = createSignal(false);
  const text = () => draft()?.value ?? props.value;
  // The write can finish before the settings snapshot reaches this window.
  createEffect(
    () => {
      const current = draft();
      return current?.revision !== undefined &&
        form.prefs.revision >= current.revision
        ? current
        : undefined;
    },
    (saved) => {
      if (saved)
        setDraft((current) => (current === saved ? undefined : current));
    },
  );
  const save = () => {
    flush();
    if (saving()) return;
    const submitted = draft();
    setSaving(true);
    form.submit(async () => {
      try {
        const revision = await form.updateWithRevision({
          customInstructions: text(),
        });
        if (submitted) {
          setDraft((current) =>
            current === submitted ? { ...submitted, revision } : current,
          );
        }
      } finally {
        setSaving(false);
      }
    }, null);
  };
  return (
    <div class="flex flex-col gap-2">
      <div class="flex items-center justify-between">
        <Label>Custom instructions</Label>
        <Show when={text() || draft() !== undefined}>
          <Button size="xs" disabled={saving()} onClick={save}>
            Save
          </Button>
        </Show>
      </div>
      <Textarea
        aria-label="Custom instructions"
        value={text()}
        onInput={(e) => setDraft({ value: e.currentTarget.value })}
        placeholder="e.g. Always reply in concise bullet points. Prefer pnpm over npm. My machine is an M-series Mac."
        class="min-h-[100px] resize-y bg-card/60 font-sans text-[12px] leading-relaxed border border-border"
      />
    </div>
  );
}
function Label(props: { children: Element }) {
  return (
    <span class="text-[11px] font-medium tracking-tight text-muted-foreground">
      {props.children}
    </span>
  );
}
