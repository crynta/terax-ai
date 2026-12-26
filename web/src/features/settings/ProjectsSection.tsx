import {
  commands,
  type ProjectConfig_Serialize,
  type SpaceMeta_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { IS_WINDOWS } from "@/core/platform";
import { useTopic } from "@/core/state";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onSettled,
  Show,
} from "solid-js";
import {
  describeError,
  FactRow,
  SectionHeader,
  SettingGroup,
  SettingRow,
  SettingsError,
  useSettings,
} from "./form";
import { PreferenceSelect } from "./preferences/controls";

type Project = {
  root: string;
  name: string;
  config?: ProjectConfig_Serialize;
  error?: string;
};

const baseName = (path: string) =>
  path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;

async function readProject(
  root: string,
  env: WorkspaceEnv,
): Promise<Project | undefined> {
  const repo = await commands.gitResolveRepo(root, env).catch(() => null);
  if (!repo) return;
  const project = { root: repo.repoRoot, name: baseName(repo.repoRoot) };
  try {
    return {
      ...project,
      config: await commands.taskProjectConfig(repo.repoRoot, env),
    };
  } catch (error) {
    return { ...project, error: describeError(error) };
  }
}

function WorkspaceRow() {
  const settings = useSettings();
  const [distros, setDistros] = createSignal<string[]>([]);
  onSettled(() => {
    let active = true;
    void commands
      .wslListDistros()
      .then((found) => {
        if (active) setDistros(found.map(({ name }) => name));
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  });
  const value = () => settings.prefs.defaultWorkspaceEnv;
  const choices = createMemo(() => {
    const ids = new Set(distros().map((name) => `wsl:${name}`));
    if (value() !== "local") ids.add(value());
    return [
      ["local", "Windows"] as const,
      ...[...ids].map(
        (id) =>
          [
            id,
            distros().includes(id.slice(4))
              ? `WSL: ${id.slice(4)}`
              : `${id.slice(4)} (unavailable)`,
          ] as const,
      ),
    ];
  });
  return (
    <SettingRow setting="defaultWorkspaceEnv">
      <PreferenceSelect
        label="New spaces run in"
        value={value()}
        choices={choices()}
        onChange={(defaultWorkspaceEnv) =>
          settings.update({ defaultWorkspaceEnv })
        }
      />
    </SettingRow>
  );
}

export function ProjectsSection() {
  const workspace = useTopic("workspace") as {
    readonly value?: { spaces: SpaceMeta_Serialize[] };
  };
  const [projects, setProjects] = createSignal<readonly Project[]>();
  const spaces = createMemo(() =>
    JSON.stringify(
      (workspace.value?.spaces ?? [])
        .filter(({ root }) => root)
        .map(({ root, env }) => [root, env]),
    ),
  );
  let request = 0;
  const load = async () => {
    const id = ++request;
    const known = JSON.parse(spaces()) as [string, WorkspaceEnv][];
    const found = await Promise.all(
      known.map(([root, env]) => readProject(root, env)),
    );
    if (id !== request) return;
    const unique = new Map(
      found.flatMap((project) => (project ? [[project.root, project]] : [])),
    );
    setProjects([...unique.values()]);
  };
  createEffect(spaces, () => void load());
  onSettled(() => {
    const focus = () => void load();
    window.addEventListener("focus", focus);
    return () => {
      request = -1;
      window.removeEventListener("focus", focus);
    };
  });

  return (
    <div class="flex flex-col gap-6">
      <SectionHeader
        title="Projects"
        description="A worktree is a second copy of a project for agents to work in."
      />
      <Show when={IS_WINDOWS}>
        <SettingGroup>
          <WorkspaceRow />
        </SettingGroup>
      </Show>
      <SettingGroup title="Worktrees that Terax creates">
        <FactRow
          setting="projects.worktrees"
          description="On a terax/ branch, with a copy of .env and .env.local."
        >
          ~/.terax/worktrees
        </FactRow>
        <SettingRow
          setting="projects.files"
          description={
            <>
              <Code>.terax/project.toml</Code> sets the folder and the branch,{" "}
              <Code>.worktreeinclude</Code> copies more files.
            </>
          }
          below={
            <pre class="rounded-lg bg-muted/60 px-3 py-2 font-mono text-[11.5px] leading-relaxed select-text">
              {
                '[worktree]\ndir = "~/worktrees/{project}/{task}"\nbranch_prefix = "me/"'
              }
            </pre>
          }
        />
      </SettingGroup>
      <SettingGroup title="Open projects" setting="projects.open">
        <For
          each={projects()}
          fallback={
            <p class="px-3.5 py-3 text-[12px] text-muted-foreground">
              {projects()
                ? "No open space has a Git project."
                : "Looking for projects."}
            </p>
          }
        >
          {(project) => (
            <div class="flex flex-col gap-1 px-3.5 py-2.5">
              <span class="text-[13px] font-medium">{project.name}</span>
              <span class="text-[11.5px] break-all text-muted-foreground">
                {project.root}
              </span>
              <Show when={project.config}>
                {(config) => (
                  <dl class="mt-1 grid grid-cols-[auto_1fr] gap-x-4 gap-y-0.5 text-[11.5px]">
                    <dt class="text-muted-foreground">Worktrees</dt>
                    <dd class="break-all">{config().worktree.dir}</dd>
                    <dt class="text-muted-foreground">New branches</dt>
                    <dd>{config().worktree.branchPrefix}…</dd>
                    <dt class="text-muted-foreground">Copied files</dt>
                    <dd>{config().worktree.include.join(", ") || "None"}</dd>
                  </dl>
                )}
              </Show>
              <SettingsError message={project.error ?? ""} />
            </div>
          )}
        </For>
      </SettingGroup>
    </div>
  );
}

function Code(props: { children: string }) {
  return <code class="font-mono text-[11px]">{props.children}</code>;
}
