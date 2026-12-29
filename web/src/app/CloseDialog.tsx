import { canOptOutOfClosePrompt, canWaitToQuit } from "@/app/close";
import type { ClosePlan } from "@/core/commands";
import { lossLines } from "@/core/losses";
import { Button } from "@/ui/button";
import { Checkbox } from "@/ui/checkbox";
import { AlertDialog } from "@/ui/dialog";
import { Label } from "@/ui/label";
import { createSignal, createUniqueId, For, Show } from "solid-js";

type TabTitle = { id: number; title: string };
type Props = {
  plan: ClosePlan | null;
  tabs: readonly TabTitle[];
  onConfirm: (optOut: boolean) => Promise<void>;
  onCancel: () => void;
  onQuitWhenDone?: () => void;
};

function describe(plan: ClosePlan, tabs: readonly TabTitle[]) {
  const dirty = plan.dirtyTabIds.length;
  const busy = plan.busyLeafIds.length;
  const target = plan.target.kind;
  const name = tabs.find((tab) => tab.id === plan.dirtyTabIds[0])?.title;
  const file = name ? `"${name}"` : "This file";
  const unsaved =
    dirty === 1
      ? "1 file has unsaved changes"
      : `${dirty} files have unsaved changes`;
  const close = { action: "Close anyway" };

  if (target === "window") {
    return {
      title: "Quit Terax?",
      action: "Quit anyway",
      message: plan.losses.length
        ? "Quitting now ends this:"
        : "This will close the Terax window.",
    };
  }
  if (target === "space") {
    return {
      title: "Delete space?",
      action: "Delete space",
      message: [
        "This will remove this space and its tabs.",
        dirty ? `${unsaved}. Deleting will discard the changes.` : "",
        busy ? "Deleting will stop running processes." : "",
      ]
        .filter(Boolean)
        .join(" "),
    };
  }
  if (target === "deletedPaths") {
    return {
      ...close,
      title: "Unsaved changes",
      message:
        dirty === 1
          ? `${file} has unsaved changes. The file has been deleted. Close anyway?`
          : `${unsaved}. They have been deleted. Close all anyway?`,
    };
  }
  if (target === "tabsToRight" || target === "otherTabs") {
    const right = target === "tabsToRight";
    const title = right ? "Close tabs to the right" : "Close other tabs";
    const busyText =
      busy === 1 ? "a process is running" : `${busy} processes are running`;
    const dirtyText =
      dirty === 1
        ? "1 tab has unsaved changes"
        : `${dirty} tabs have unsaved changes`;
    const processes = busy === 1 ? "process" : "processes";
    const place = right
      ? busy === 1
        ? "a tab to the right"
        : "tabs to the right"
      : busy === 1
        ? "another tab"
        : "other tabs";
    const message =
      !dirty && !busy
        ? right
          ? "Close all tabs to the right?"
          : "Close all other tabs?"
        : dirty && busy
          ? `${dirtyText} and ${busyText}. Closing will discard the changes and stop the ${processes}. Close anyway?`
          : dirty === 1
            ? `${name ? `${file} has unsaved changes` : dirtyText}. Close it anyway?`
            : dirty
              ? `${dirtyText}. Closing will discard them. Close anyway?`
              : `${busy === 1 ? "A process is running" : busyText} in ${place}. Closing will stop ${busy === 1 ? "it" : "them"}. Close anyway?`;
    return { ...close, title, message };
  }
  if (dirty) {
    return {
      ...close,
      title: "Unsaved changes",
      message: `${file} has unsaved changes. Close anyway?`,
    };
  }
  if (!busy) {
    return {
      ...close,
      title: target === "leaf" ? "Close pane?" : "Close tab?",
      message:
        target === "leaf"
          ? "This will close the pane."
          : "This will close the tab.",
    };
  }
  return {
    ...close,
    title: "Close terminal?",
    message:
      target === "leaf"
        ? "A process is running. Closing this pane will stop it."
        : "A process is running. Closing this tab will stop it.",
  };
}

function Prompt(props: Omit<Props, "plan"> & { plan: ClosePlan }) {
  const [optOut, setOptOut] = createSignal(false);
  const id = createUniqueId();
  const description = () => describe(props.plan, props.tabs);
  const eligible = () => canOptOutOfClosePrompt(props.plan);
  return (
    <AlertDialog
      title={description().title}
      description={description().message}
      onDismiss={props.onCancel}
    >
      <Show when={props.plan.losses.length}>
        <ul class="-mt-3 list-disc pl-5 text-sm break-words">
          <For each={lossLines(props.plan.losses)}>
            {(line) => <li>{line}</li>}
          </For>
        </ul>
      </Show>
      <Show when={eligible()}>
        <div class="-mt-3 flex items-center justify-center gap-2 sm:justify-start">
          <Checkbox id={id} checked={optOut()} onCheckedChange={setOptOut} />
          <Label for={id} class="font-normal text-[12px] text-muted-foreground">
            Don't ask again about running processes
          </Label>
        </div>
      </Show>
      <div class="flex flex-wrap justify-end gap-2">
        <Button
          data-dialog-initial-focus
          variant="ghost"
          onClick={() => props.onCancel()}
        >
          Cancel
        </Button>
        <Show when={canWaitToQuit(props.plan) && props.onQuitWhenDone}>
          {(wait) => (
            <Button variant="outline" onClick={() => wait()()}>
              Quit when done
            </Button>
          )}
        </Show>
        <Button
          variant="destructive"
          onClick={() => void props.onConfirm(eligible() && optOut())}
        >
          {description().action}
        </Button>
      </div>
    </AlertDialog>
  );
}

export function CloseDialog(props: Props) {
  return (
    <Show when={props.plan} keyed>
      {(plan) => (
        <Prompt
          plan={plan}
          tabs={props.tabs}
          onConfirm={props.onConfirm}
          onCancel={props.onCancel}
          onQuitWhenDone={props.onQuitWhenDone}
        />
      )}
    </Show>
  );
}
