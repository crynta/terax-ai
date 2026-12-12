import {
  type ApplyMode,
  commands,
  type GitChangedFile_Serialize,
  type GitFileDiff_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import {
  notifyFilesDiscarded,
  notifyRepositoryChanged,
} from "@/core/gitChanges";
import { Button } from "@/ui/button";
import { Dialog } from "@/ui/dialog";
import { createSignal, For, onCleanup, onSettled, Show } from "solid-js";

export type HunkTarget = { file: GitChangedFile_Serialize; staged: boolean };

export function HunkDialog(props: {
  repoRoot: string;
  workspace: WorkspaceEnv | null;
  target: HunkTarget;
  onDismiss(): void;
}) {
  const [diff, setDiff] = createSignal<GitFileDiff_Serialize>();
  const [loading, setLoading] = createSignal(true);
  const [pending, setPending] = createSignal<ApplyMode>();
  const [confirmation, setConfirmation] = createSignal<string>();
  const [error, setError] = createSignal<string>();
  const [message, setMessage] = createSignal<string>();
  const scope = () =>
    ({ kind: props.target.staged ? "staged" : "unstaged" }) as const;
  let active = true;
  let applying = false;
  onCleanup(() => {
    active = false;
  });

  async function load() {
    setLoading(true);
    const { path, originalPath } = props.target.file;
    try {
      const result = await commands.gitDiffFile(
        props.repoRoot,
        scope(),
        path,
        originalPath,
        false,
        props.workspace,
      );
      if (active) setDiff(result);
    } catch (cause) {
      if (active) {
        setDiff(undefined);
        setError(String(cause));
      }
    } finally {
      if (active) setLoading(false);
    }
  }
  onSettled(() => {
    void load();
  });

  async function apply(id: string, mode: ApplyMode) {
    if (applying || loading()) return;
    applying = true;
    setPending(mode);
    setConfirmation(undefined);
    setError(undefined);
    setMessage(undefined);
    const { path, originalPath } = props.target.file;
    const { repoRoot, workspace } = props;
    try {
      const result = await commands.gitApplyHunks(
        repoRoot,
        {
          scope: scope(),
          path,
          oldPath: originalPath,
          mode,
          selection: { kind: "hunks", items: [{ id }] },
        },
        workspace,
      );
      if (result.applied) {
        if (mode === "revert")
          notifyFilesDiscarded(repoRoot, workspace, [path]);
        notifyRepositoryChanged(repoRoot, workspace);
      }
      if (!active) return;
      if (result.applied)
        setMessage(
          mode === "revert"
            ? "Hunk discarded."
            : mode === "stage"
              ? "Hunk staged."
              : "Hunk unstaged.",
        );
      else setError(result.refusal?.message ?? "Git did not apply the hunk.");
      await load();
    } catch (cause) {
      if (active) setError(String(cause));
    } finally {
      applying = false;
      if (active) setPending(undefined);
    }
  }

  return (
    <Dialog
      title={props.target.staged ? "Staged hunks" : "Unstaged hunks"}
      wide
      onDismiss={() => {
        if (!applying) props.onDismiss();
      }}
    >
      <p class="break-all text-xs text-muted-foreground">
        {props.target.file.path}
      </p>
      <Show when={error()}>
        {(text) => (
          <p role="alert" class="break-words text-xs text-destructive">
            {text()}
          </p>
        )}
      </Show>
      <Show when={message()}>
        {(text) => (
          <p role="status" class="text-xs text-muted-foreground">
            {text()}
          </p>
        )}
      </Show>
      <Show when={pending()}>
        {(mode) => (
          <p role="status" class="text-xs text-muted-foreground">
            {mode() === "revert"
              ? "Discarding hunk…"
              : mode() === "stage"
                ? "Staging hunk…"
                : "Unstaging hunk…"}
          </p>
        )}
      </Show>
      <Show when={loading() && !pending()}>
        <p role="status" class="text-xs text-muted-foreground">
          Loading hunks…
        </p>
      </Show>
      <Show when={!loading() && !diff() && error()}>
        <Button
          size="sm"
          variant="secondary"
          onClick={() => {
            setError(undefined);
            void load();
          }}
        >
          Retry
        </Button>
      </Show>
      <Show when={diff()}>
        {(result) => (
          <>
            <Show when={!result().hunks.length}>
              <p class="text-xs text-muted-foreground">
                {result().unchanged
                  ? "No changes remain in this view."
                  : "No text hunks are available for this change."}
              </p>
            </Show>
            <Show when={result().truncated}>
              <p class="text-xs text-muted-foreground">
                Showing a limited set of hunks.
              </p>
            </Show>
            <div class="max-h-[55vh] space-y-2 overflow-auto">
              <For each={result().hunks} keyed={(hunk) => hunk.id}>
                {(hunk) => (
                  <section class="overflow-hidden rounded-md border border-border">
                    <div class="flex flex-wrap items-center gap-1 bg-muted/55 p-2 text-xs">
                      <code
                        class="min-w-0 flex-1 truncate"
                        title={hunk().header}
                      >
                        {hunk().header}
                      </code>
                      <Button
                        size="xs"
                        variant="secondary"
                        disabled={!!pending() || loading()}
                        onClick={() =>
                          void apply(
                            hunk().id,
                            props.target.staged ? "unstage" : "stage",
                          )
                        }
                      >
                        {props.target.staged ? "Unstage Hunk" : "Stage Hunk"}
                      </Button>
                      <Show when={!props.target.staged}>
                        <Button
                          size="xs"
                          variant="ghost"
                          disabled={!!pending() || loading()}
                          onClick={() => setConfirmation(hunk().id)}
                        >
                          Discard Hunk
                        </Button>
                      </Show>
                    </div>
                    <pre class="overflow-x-auto py-1 text-[11px] leading-relaxed">
                      <For each={hunk().lines} keyed={false}>
                        {(line) => (
                          <span
                            class={[
                              "block min-w-fit px-2",
                              line().kind === "add" &&
                                "bg-emerald-500/10 text-emerald-600 dark:text-emerald-400",
                              line().kind === "remove" &&
                                "bg-rose-500/10 text-rose-600 dark:text-rose-400",
                            ]}
                          >
                            {line().kind === "add"
                              ? "+"
                              : line().kind === "remove"
                                ? "-"
                                : " "}
                            {line().text}
                            {line().noNewline
                              ? "\n\\ No newline at end of file"
                              : ""}
                          </span>
                        )}
                      </For>
                    </pre>
                  </section>
                )}
              </For>
            </div>
          </>
        )}
      </Show>
      <Show
        when={confirmation()}
        fallback={
          <div class="flex justify-end">
            <Button
              size="sm"
              variant="secondary"
              disabled={!!pending()}
              onClick={props.onDismiss}
            >
              Close
            </Button>
          </div>
        }
      >
        {(id) => (
          <div class="flex flex-wrap items-center justify-end gap-2">
            <p class="mr-auto text-xs text-muted-foreground">
              Discard this hunk? This cannot be undone.
            </p>
            <Button
              size="sm"
              variant="secondary"
              onClick={() => setConfirmation(undefined)}
            >
              Cancel
            </Button>
            <Button
              size="sm"
              variant="destructive"
              onClick={() => void apply(id(), "revert")}
            >
              Discard
            </Button>
          </div>
        )}
      </Show>
    </Dialog>
  );
}
