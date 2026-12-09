import { menuRow } from "@/ui/menuStyles";
import type { Item } from "@kobalte/core/dropdown-menu";
import { commands, type WorkspaceEnv } from "@/core/commands";
import { LazyDropdown } from "@/ui/lazy-dropdown";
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
import {
  ArrowDown01Icon,
  Folder01Icon,
  Home03Icon,
  MoreHorizontalIcon,
} from "@hugeicons/core-free-icons";
import { createEffect, createMemo, createSignal, For, Show } from "solid-js";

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
    <Show
      when={directory()}
      fallback={
        <span class="text-xs text-muted-foreground/70">no directory</span>
      }
    >
      <Breadcrumb>
        <BreadcrumbList class="gap-1 text-xs sm:gap-1.5">
          <Show when={parents()[0]}>
            {(first) => (
              <BreadcrumbSegment segment={first()} onCd={props.onCd} />
            )}
          </Show>
          <Show when={middle().length}>
            <BreadcrumbItem class="md:hidden">
              <LazyDropdown
                label="Hidden folders"
                class="min-w-44"
                trigger={(bindings) => (
                  <button
                    {...bindings}
                    type="button"
                    title="Show hidden folders"
                    aria-label="Show hidden folders"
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
                {(close, DropdownItem) => (
                  <For each={middle()}>
                    {(segment) => (
                      <DropdownItem
                        as="button"
                        type="button"
                        class={menuRow}
                        onSelect={() => {
                          close();
                          props.onCd(segment.fullPath);
                        }}
                      >
                        <Icon
                          icon={segment.isHome ? Home03Icon : Folder01Icon}
                          class="size-3.5 text-muted-foreground"
                          strokeWidth={1.75}
                        />
                        <span class="truncate">
                          {segment.isHome ? "Home" : segment.label}
                        </span>
                      </DropdownItem>
                    )}
                  </For>
                )}
              </LazyDropdown>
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

function CurrentDirectory(props: {
  segment: Segment;
  onCd: (path: string) => void;
  showHidden?: boolean;
  environment?: WorkspaceEnv | null;
}) {
  return (
    <LazyDropdown
      label="Subfolders"
      class="max-h-[min(18rem,var(--kb-popper-content-available-height))]"
      trigger={(bindings) => (
        <button
          {...bindings}
          type="button"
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
      {(close, DropdownItem) => (
        <DirectoryEntries
          Item={DropdownItem}
          path={props.segment.fullPath}
          showHidden={props.showHidden ?? false}
          environment={props.environment ?? null}
          onSelect={(path) => {
            close();
            props.onCd(path);
          }}
        />
      )}
    </LazyDropdown>
  );
}

function DirectoryEntries(props: {
  Item: typeof Item;
  path: string;
  showHidden: boolean;
  environment: WorkspaceEnv | null;
  onSelect: (path: string) => void;
}) {
  const [result, setResult] = createSignal<string[] | string>();
  createEffect(
    () => ({
      path: props.path,
      showHidden: props.showHidden,
      environment: props.environment,
    }),
    ({ path, showHidden, environment }) => {
      let active = true;
      setResult(undefined);
      void commands.listSubdirs(path, showHidden, environment).then(
        (children) => {
          if (active) setResult(children);
        },
        (error: unknown) => {
          if (active) setResult(String(error));
        },
      );
      return () => {
        active = false;
      };
    },
  );
  const names = () => {
    const entries = result();
    return Array.isArray(entries) ? entries : [];
  };
  const message = () => {
    const entries = result();
    return typeof entries === "string"
      ? entries
      : entries
        ? "No subfolders"
        : "Loading…";
  };
  return (
    <Show
      when={names().length}
      fallback={
        <div role="status" class="px-2 py-1.5 text-xs text-muted-foreground">
          {message()}
        </div>
      }
    >
      <For each={names()}>
        {(name) => (
          <props.Item
            as="button"
            type="button"
            class={menuRow}
            onSelect={() => {
              const path = props.path;
              props.onSelect(
                path.endsWith("/") ? path + name : `${path}/${name}`,
              );
            }}
          >
            <Icon
              icon={Folder01Icon}
              class="size-3.5 text-muted-foreground"
              strokeWidth={1.75}
            />
            {name}
          </props.Item>
        )}
      </For>
    </Show>
  );
}
