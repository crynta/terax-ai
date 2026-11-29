import { ShellDialog } from "@/app/ShellDialog";
import { commands, type WorkspaceEnv } from "@/core/commands";
import { Button } from "@/ui/button";
import { Input } from "@/ui/input";
import { createSignal, onSettled } from "solid-js";

export function NewFileDialog(props: {
  root: string | null;
  spaceId: string;
  env: WorkspaceEnv;
  dismiss(): void;
}) {
  let input!: HTMLInputElement;
  let submitting = false;
  let created: { path: string; spaceId: string } | undefined;
  const [error, setError] = createSignal("");
  onSettled(() => {
    input.focus();
    input.setSelectionRange(0, 8);
  });
  async function create(event: SubmitEvent) {
    event.preventDefault();
    if (submitting) return;
    const name = input.value.trim();
    if (!props.root || !name || name.includes("..")) {
      setError(
        !props.root
          ? "No workspace root"
          : !name
            ? "Name is required"
            : "Path must be relative",
      );
      return;
    }
    const path = name.startsWith("/")
      ? name
      : `${props.root.replace(/\/$/, "")}/${name}`;
    const spaceId = props.spaceId;
    submitting = true;
    try {
      if (created?.path !== path || created.spaceId !== spaceId) {
        await commands.fsCreateFile(path, props.env);
        created = { path, spaceId };
      }
      await commands.workspaceCommand({
        kind: "openTab",
        spaceId,
        activate: true,
        tab: { kind: "editor", path, pin: true },
      });
      props.dismiss();
    } catch (reason) {
      setError(String(reason));
    } finally {
      submitting = false;
    }
  }
  return (
    <ShellDialog title="New file" onDismiss={props.dismiss}>
      <form onSubmit={create} class="flex flex-col gap-3">
        <label for="shell-filename" class="text-xs text-muted-foreground">
          Filename (relative to workspace root). The extension determines the
          language mode.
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
    </ShellDialog>
  );
}
