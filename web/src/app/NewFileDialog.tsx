import { commands, type WorkspaceEnv } from "@/core/commands";
import { errorText } from "@/core/errorText";
import { openPinnedEditor } from "@/features/panes";
import { Button } from "@/ui/button";
import { Dialog } from "@/ui/dialog";
import { Input } from "@/ui/input";
import { createSignal } from "solid-js";

export function NewFileDialog(props: {
  root: string | null;
  cardId?: number;
  spaceId: string;
  env: WorkspaceEnv;
  dismiss(): void;
}) {
  let input!: HTMLInputElement;
  let submitting = false;
  let created: { path: string; spaceId: string } | undefined;
  const [error, setError] = createSignal("");
  async function create(event: SubmitEvent) {
    event.preventDefault();
    if (submitting) return;
    const name = input.value.trim();
    if (!props.root || !name || name.includes("..")) {
      setError(
        !props.root
          ? "Open a folder first"
          : !name
            ? "Enter a name"
            : "The name cannot contain ..",
      );
      return;
    }
    const path = /^(?:[\\/]|[a-z]:[\\/])/i.test(name)
      ? name
      : `${props.root.replace(/[\\/]+$/, "")}/${name}`;
    const { spaceId, root, env, cardId } = props;
    submitting = true;
    try {
      if (created?.path !== path || created.spaceId !== spaceId) {
        await commands.fsCreateFile(path, env);
        created = { path, spaceId };
      }
      await openPinnedEditor(spaceId, root, env, path, cardId);
      props.dismiss();
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      submitting = false;
    }
  }
  return (
    <Dialog
      title="New file"
      onDismiss={props.dismiss}
      initialFocus={() => {
        input.setSelectionRange(0, 8);
        return input;
      }}
    >
      <form onSubmit={create} class="flex flex-col gap-3">
        <label for="shell-filename" class="text-xs text-muted-foreground">
          Name <span class="break-all">in {props.root ?? "no folder"}</span>
        </label>
        <Input
          id="shell-filename"
          ref={input}
          value="untitled.txt"
          onInput={() => setError("")}
        />
        <span role="status" class="text-xs text-destructive">
          {error()}
        </span>
        <div class="flex justify-end gap-2">
          <Button type="button" variant="ghost" onClick={props.dismiss}>
            Cancel
          </Button>
          <Button type="submit">Create</Button>
        </div>
      </form>
    </Dialog>
  );
}
