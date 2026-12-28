import { commands, type WorkspaceEnv } from "@/core/commands";
import { type Segment, segmentsFromCwd } from "@/features/statusbar/pathUtils";
import { Badge } from "@/ui/badge";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@/ui/breadcrumb";
import { Icon } from "@/ui/Icon";
import { MenuItem } from "@/ui/menu-items";
import { DropdownMenu } from "@/ui/menu-popup";
import {
  ArrowDown01Icon,
  Folder01Icon,
  Home03Icon,
  MoreHorizontalIcon,
} from "@hugeicons/core-free-icons";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  flush,
  onCleanup,
  Show,
} from "solid-js";

export function CwdBreadcrumb(props: {
  cwd: string | null;
  filePath?: string | null;
  home: string | null;
  onCd: (path: string) => void;
  showHidden?: boolean;
  environment?: WorkspaceEnv | null;
}) {
  const file = createMemo(() => {
    const path = props.filePath?.replace(/\\/g, "/");
    if (!path) return;
    const split = path.lastIndexOf("/");
    return {
      dir: split > 0 ? path.slice(0, split) : "/",
      name: path.slice(split + 1),
    };
  });
  const directory = () => file()?.dir ?? props.cwd;
  const segments = createMemo(() =>
    segmentsFromCwd(directory() ?? "/", props.home),
  );
  const parents = createMemo(() =>
    file() ? segments() : segments().slice(0, -1),
  );
  const middle = createMemo(() => parents().slice(1));

  return (
    <Show when={directory()}>
      <Breadcrumb>
        <BreadcrumbList class="gap-1 text-xs sm:gap-1.5">
          <Show when={parents()[0]}>
            {(first) => (
              <BreadcrumbSegment segment={first()} onCd={props.onCd} />
            )}
          </Show>
          <Show when={middle().length}>
            <BreadcrumbItem class="md:hidden">
              <DropdownMenu
                label="Hidden folders"
                side="top"
                class="[--menu-content-min-width:11rem]"
                trigger={(trigger) => (
                  <button
                    type="button"
                    title="Show hidden folders"
                    aria-label="Show hidden folders"
                    aria-haspopup="menu"
                    aria-expanded={trigger.open() ? "true" : "false"}
                    aria-controls={trigger.open() ? trigger.id : undefined}
                    id={trigger.triggerId}
                    onKeyDown={trigger.onKeyDown}
                    onClick={trigger.toggle}
                    class="flex items-center rounded-sm px-1 text-muted-foreground hover:bg-accent hover:text-foreground"
                  >
                    <Icon
                      icon={MoreHorizontalIcon}
                      class="size-3"
                      strokeWidth={1.75}
                    />
                  </button>
                )}
              >
                {() => (
                  <For each={middle()}>
                    {(segment) => (
                      <MenuItem onSelect={() => props.onCd(segment.fullPath)}>
                        <Icon
                          icon={segment.isHome ? Home03Icon : Folder01Icon}
                          class="size-3.5 text-muted-foreground"
                          strokeWidth={1.75}
                        />
                        <span class="truncate">
                          {segment.isHome ? "Home" : segment.label}
                        </span>
                      </MenuItem>
                    )}
                  </For>
                )}
              </DropdownMenu>
            </BreadcrumbItem>
            <BreadcrumbSeparator class="md:hidden [&>svg]:size-3" />
          </Show>
          <For each={middle()}>
            {(segment) => (
              <BreadcrumbSegment
                segment={segment}
                onCd={props.onCd}
                class="max-md:hidden"
              />
            )}
          </For>
          <BreadcrumbItem>
            <Show
              when={file()}
              fallback={
                <CurrentDirectory
                  segment={segments()[segments().length - 1]}
                  onCd={props.onCd}
                  environment={props.environment}
                  showHidden={props.showHidden}
                />
              }
            >
              {(activeFile) => (
                <BreadcrumbPage class="text-foreground">
                  {activeFile().name}
                </BreadcrumbPage>
              )}
            </Show>
          </BreadcrumbItem>
        </BreadcrumbList>
      </Breadcrumb>
    </Show>
  );
}

function SegmentLabel(props: { segment: Segment }) {
  return (
    <>
      <Show when={props.segment.isHome}>
        <Icon icon={Home03Icon} class="size-3" strokeWidth={1.75} />
      </Show>
      {props.segment.isHome ? "Home" : props.segment.label}
    </>
  );
}

function BreadcrumbSegment(props: {
  segment: Segment;
  onCd: (path: string) => void;
  class?: string;
}) {
  return (
    <>
      <BreadcrumbItem class={props.class}>
        <button
          type="button"
          onClick={() => props.onCd(props.segment.fullPath)}
          class="cursor-pointer transition-colors hover:text-foreground"
        >
          <Badge
            variant="outline"
            class="gap-1 text-muted-foreground hover:text-foreground"
          >
            <SegmentLabel segment={props.segment} />
          </Badge>
        </button>
      </BreadcrumbItem>
      <BreadcrumbSeparator class={`[&>svg]:size-3 ${props.class ?? ""}`} />
    </>
  );
}

/** A slow disk or network must not swallow the click. */
const PATIENCE = 150;

function CurrentDirectory(props: {
  segment: Segment;
  onCd: (path: string) => void;
  showHidden?: boolean;
  environment?: WorkspaceEnv | null;
}) {
  const [folders, setFolders] = createSignal<string[] | string>();
  let asked = 0;
  let dismiss: (() => void) | undefined;
  const cancel = () => {
    asked++;
    dismiss?.();
    dismiss = undefined;
  };
  onCleanup(() => {
    asked++;
  });
  // Folders of the place before must not be offered for the new one.
  createEffect(
    () =>
      JSON.stringify([
        props.segment.fullPath,
        props.showHidden,
        props.environment,
      ]),
    (_, before) => {
      if (before !== undefined) cancel();
    },
  );
  // The menu opens above its button, so one that fills up later would grow
  // upwards under the eyes.
  const open = (show: () => void) => {
    const ticket = ++asked;
    setFolders(undefined);
    const once = () => {
      clearTimeout(timer);
      if (ticket !== asked || shown) return;
      shown = true;
      show();
    };
    let shown = false;
    const timer = setTimeout(once, PATIENCE);
    commands
      .listSubdirs(
        props.segment.fullPath,
        props.showHidden ?? false,
        props.environment ?? null,
      )
      .catch(String)
      .then((found) => {
        if (ticket !== asked) return;
        setFolders(found);
        flush();
        once();
      });
  };
  const names = () => {
    const found = folders();
    return Array.isArray(found) ? found : [];
  };
  return (
    <DropdownMenu
      label="Subfolders"
      side="top"
      class="[--menu-content-max-height:18rem]"
      trigger={(trigger) => (
        <button
          type="button"
          aria-haspopup="menu"
          aria-expanded={trigger.open() ? "true" : "false"}
          aria-controls={trigger.open() ? trigger.id : undefined}
          id={trigger.triggerId}
          onKeyDown={(event) => {
            if (event.key === "Escape") asked++;
            const opens = ["Enter", " ", "ArrowDown", "ArrowUp"];
            if (trigger.open() || !opens.includes(event.key))
              return trigger.onKeyDown(event);
            event.preventDefault();
            if (event.repeat) return;
            const button = event.currentTarget;
            const { key } = event;
            open(() =>
              trigger.show(button, key === "ArrowUp" ? "last" : "first"),
            );
          }}
          onClick={(event) => {
            if (trigger.open()) return trigger.toggle(event);
            const button = event.currentTarget;
            open(() => trigger.show(button));
          }}
          class="flex cursor-pointer items-center gap-1 rounded-sm px-1 py-0.5 text-foreground hover:bg-accent"
        >
          <SegmentLabel segment={props.segment} />
          <Icon
            icon={ArrowDown01Icon}
            class="size-3 opacity-70"
            strokeWidth={2}
          />
        </button>
      )}
    >
      {(close) => {
        dismiss = () => close(false);
        return (
          <For
            each={names()}
            fallback={
              <div
                role="status"
                class="px-2 py-1.5 text-xs text-muted-foreground"
              >
                {folders() === undefined
                  ? "Loading…"
                  : typeof folders() === "string"
                    ? folders()
                    : "No subfolders"}
              </div>
            }
          >
            {(name) => (
              <MenuItem
                onSelect={() => {
                  const path = props.segment.fullPath;
                  props.onCd(
                    path.endsWith("/") ? path + name : `${path}/${name}`,
                  );
                }}
              >
                <Icon
                  icon={Folder01Icon}
                  class="size-3.5 text-muted-foreground"
                  strokeWidth={1.75}
                />
                <span class="truncate">{name}</span>
              </MenuItem>
            )}
          </For>
        );
      }}
    </DropdownMenu>
  );
}
