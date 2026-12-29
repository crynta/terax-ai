import { reportError } from "@/app/close";
import { commands } from "@/core/commands";
import { useTopic } from "@/core/state";
import { shortAgent } from "@/features/agents";
import {
  type Agents,
  elapsed,
  paneOf,
  type Sources,
  type Terminals,
} from "@/features/agents/lib/agentList";
import {
  type FoundTopic,
  foundRows,
  foundSessions,
} from "@/features/agents/lib/foundSessions";
import { title } from "@/features/agents/lib/projects";
import { sessionsToOpen } from "@/features/agents/lib/sessions";
import { paletteActions } from "@/features/palette/actions";
import {
  type PaletteAction,
  ShellPalette,
} from "@/features/palette/ShellPalette";
import { useTheme } from "@/features/theme";
import { listBuiltinThemes } from "@/features/theme/themes";
import { AiChat02Icon } from "@hugeicons/core-free-icons";
import { type ComponentProps, createMemo, onCleanup } from "solid-js";

type Props = Parameters<typeof paletteActions>[0] &
  Pick<
    ComponentProps<typeof ShellPalette>,
    | "initialMode"
    | "folder"
    | "env"
    | "showHidden"
    | "onOpenFile"
    | "onDismiss"
    | "insertCommand"
  > & { onActivateSession(tabId: number, leafId: number): void };

const STATES: Partial<Record<string, string>> = {
  needs: "Waiting for you",
  failed: "Failed",
  unread: "Done",
  working: "Working",
};

/** Sessions of every project, so any of them is a few letters away. */
function createSessions(props: Props) {
  const terminals = useTopic("agents") as { value?: Terminals };
  const agents = useTopic("orchestration:agents") as { value?: Agents };
  const found = useTopic("agents:found") as { value?: FoundTopic };
  const watch = (on: boolean) => void foundSessions.watch(on).catch(() => {});
  watch(true);
  onCleanup(() => watch(false));
  const now = Date.now();
  const from = (): Sources => ({
    agents: agents.value ?? {},
    terminals: terminals.value ?? {},
    tabs: props.tabs,
    activeTabId: props.activeTab?.id,
    found: Object.fromEntries(
      foundRows(found.value).map((row) => [row.key, row]),
    ),
    projects: found.value?.projects,
    panes: found.value?.panes,
    agentProjects: found.value?.agentProjects,
  });
  const open = async (key: string, actionKey: string | undefined) => {
    const pane = paneOf(key, from());
    if (pane) return props.onActivateSession(pane.tabId, pane.leafId);
    if (!agents.value?.[key]) return foundSessions.open(actionKey ?? key);
    props.switchTab((await commands.orchOpenTerminal(key)).tabId);
  };
  return createMemo((): PaletteAction[] =>
    sessionsToOpen(from()).map(({ key, item }) => {
      const ago = elapsed(item.activeAt ?? now, now);
      return {
        id: `session:${key}`,
        title: item.title || item.name,
        group: item.saved ? "Recent sessions" : "Sessions",
        keywords: [
          "session",
          "agent",
          item.agent,
          title(item.project ?? "") ?? "",
          item.where ?? "",
        ],
        icon: AiChat02Icon,
        trailing: [
          title(item.project ?? "") || shortAgent(item.agent),
          STATES[item.mark] ?? (ago && `${ago} ago`),
        ]
          .filter(Boolean)
          .join(" · "),
        run: () => void open(key, item.actionKey).catch(reportError),
      };
    }),
  );
}

export default function WorkspacePalette(props: Props) {
  const theme = useTheme();
  const sessions = createSessions(props);
  const actions = createMemo(() => [...sessions(), ...paletteActions(props)]);
  const themes = createMemo(() =>
    [...listBuiltinThemes(), ...theme.customThemes].map(({ id, name }) => ({
      id,
      name,
    })),
  );
  return (
    <ShellPalette
      initialMode={props.initialMode}
      root={props.root}
      folder={props.folder ?? props.root}
      env={props.env}
      showHidden={props.showHidden}
      actions={actions()}
      onOpenFile={props.onOpenFile}
      onOpenContentHit={props.onOpenFile}
      insertCommand={props.insertCommand}
      themes={themes()}
      themeId={theme.themeId}
      onPreviewTheme={theme.previewThemeId}
      onCommitTheme={(id) => void theme.setThemeId(id).catch(reportError)}
      onDismiss={props.onDismiss}
    />
  );
}
