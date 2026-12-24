import { ProjectGlyph } from "@/ui/ProjectGlyph";
import { elapsed } from "@/features/agents/lib/agentList";
import {
  foldText,
  type Project,
  type stateOf,
  wordsOf,
} from "@/features/agents/lib/projects";
import { Icon } from "@/ui/Icon";
import { Popover } from "@/ui/Popover";
import {
  ArrowDown01Icon,
  Cancel01Icon,
  DashboardSquare01Icon,
  Message02Icon,
  Search01Icon,
} from "@hugeicons/core-free-icons";
import { createMemo, createSignal, For, onSettled, Show } from "solid-js";

export function ProjectIcon(props: { project: Project }) {
  return (
    <span class="agent-mark">
      <Show
        when={props.project.root}
        fallback={<Icon icon={Message02Icon} size={16} strokeWidth={1.75} />}
      >
        <ProjectGlyph
          name={props.project.name}
          root={props.project.root}
          icon={props.project.icon}
        />
      </Show>
    </span>
  );
}

export function SearchField(props: {
  query: string;
  onQuery(text: string): void;
  onClose(): void;
  onDown(): void;
  onEnter(): void;
}) {
  let input!: HTMLInputElement;
  onSettled(() => {
    input.focus();
    input.setSelectionRange(input.value.length, input.value.length);
  });
  return (
    <div class="agent-title">
      <Icon icon={Search01Icon} size={16} strokeWidth={2} class="mx-px" />
      <input
        ref={input}
        type="search"
        aria-label="Search sessions"
        placeholder="Search all sessions"
        value={props.query}
        onInput={(event) => props.onQuery(event.currentTarget.value)}
        onKeyDown={(event) => {
          if (event.isComposing) return;
          const act = {
            Escape: props.onClose,
            ArrowDown: props.onDown,
            Enter: props.onEnter,
          }[event.key];
          if (!act) return;
          event.preventDefault();
          event.stopPropagation();
          act();
        }}
      />
      <button type="button" aria-label="Close search" onClick={props.onClose}>
        <Icon icon={Cancel01Icon} size={15} strokeWidth={2} />
      </button>
    </div>
  );
}

/** Says which projects are in view, and changes it. */
export function ProjectPicker(props: {
  projects: readonly Project[];
  chosen?: Project;
  now: number;
  state(project: Project): ReturnType<typeof stateOf>;
  onChoose(root?: string): void;
}) {
  const [query, setQuery] = createSignal("");
  const [index, setIndex] = createSignal(0);
  const matches = createMemo<(Project | undefined)[]>(() => {
    const words = wordsOf(query());
    const found = props.projects.filter(({ name, root }) => {
      const text = foldText(`${name} ${root}`);
      return words.every((word) => text.includes(word));
    });
    return words.length ? found : [undefined, ...found];
  });
  const at = () => Math.min(index(), matches().length - 1);
  return (
    <>
      <Popover
        label="Choose a project"
        class="agent-picker w-64 gap-0 p-1.5"
        offset={5}
        initialFocus="input"
        onOpen={() => {
          setQuery("");
          setIndex(0);
        }}
        trigger={({ id, open, toggle }) => (
          <button
            type="button"
            class="agent-title agent-choose"
            data-chosen={props.chosen ? "" : undefined}
            aria-haspopup="dialog"
            aria-controls={id}
            aria-expanded={open() ? "true" : "false"}
            title={props.chosen?.root ?? "Show one project"}
            onClick={toggle}
          >
            <Show when={props.chosen}>
              {(project) => <ProjectIcon project={project()} />}
            </Show>
            <span class="agent-name">
              {props.chosen?.name ?? "All projects"}
            </span>
            <Icon icon={ArrowDown01Icon} size={11} strokeWidth={2} />
          </button>
        )}
      >
        {(close) => {
          let list!: HTMLUListElement;
          const choose = (project?: Project) => {
            close();
            props.onChoose(project?.root);
          };
          return (
            <>
              <input
                type="search"
                aria-label="Find a project"
                placeholder="Find a project"
                value={query()}
                onInput={(event) => {
                  setQuery(event.currentTarget.value);
                  setIndex(0);
                }}
                onKeyDown={(event) => {
                  if (event.isComposing || !matches().length) return;
                  const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
                  if (event.key === "Enter") choose(matches()[at()]);
                  else if (step) {
                    const next =
                      (at() + step + matches().length) % matches().length;
                    setIndex(next);
                    list.children[next]?.scrollIntoView?.({ block: "nearest" });
                  } else return;
                  event.preventDefault();
                }}
              />
              <ul ref={list}>
                <For
                  each={matches()}
                  keyed={(project) => project?.root ?? "all"}
                  fallback={<li class="agent-hint">No project matches.</li>}
                >
                  {(project, row) => {
                    const state = createMemo(() => {
                      const here = project();
                      return here
                        ? props.state(here)
                        : { mark: "", text: "", working: 0 };
                    });
                    return (
                      <li
                        class="agent-head"
                        data-mark={state().mark}
                        data-active={row() === at() ? "" : undefined}
                      >
                        <button
                          type="button"
                          class="agent-row"
                          aria-current={
                            project()?.root === props.chosen?.root
                              ? "true"
                              : undefined
                          }
                          title={project()?.root}
                          onPointerMove={() => setIndex(row())}
                          onClick={() => choose(project())}
                        >
                          <Show
                            when={project()}
                            fallback={
                              <span class="agent-mark">
                                <Icon
                                  icon={DashboardSquare01Icon}
                                  size={14}
                                  strokeWidth={1.75}
                                />
                              </span>
                            }
                          >
                            {(project) => <ProjectIcon project={project()} />}
                          </Show>
                          <span class="agent-name">
                            {project()?.name ?? "All projects"}
                          </span>
                          <span class="agent-end">
                            <span>
                              {state().text ||
                                elapsed(project()?.at || props.now, props.now)}
                            </span>
                            <i />
                          </span>
                        </button>
                      </li>
                    );
                  }}
                </For>
              </ul>
            </>
          );
        }}
      </Popover>
      <Show when={props.chosen}>
        <button
          type="button"
          class="agent-all"
          aria-label="Show all projects"
          title="Show all projects"
          onClick={() => props.onChoose()}
        >
          <Icon icon={Cancel01Icon} size={15} strokeWidth={2} />
        </button>
      </Show>
      <span class="flex-1" />
    </>
  );
}
