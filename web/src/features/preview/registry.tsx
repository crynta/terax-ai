import { reportError } from "@/app/close";
import { commands, type Tab, type WorkspaceEnv } from "@/core/commands";
import type { PaneContentRegistry } from "@/features/panes";
import { isMarkdownPath } from "@/core/utils";
import { createSignal, lazy, Loading } from "solid-js";

const Preview = lazy(() => import("./PreviewPane"), { export: "PreviewPane" });
const Markdown = lazy(() => import("@/features/markdown"), {
  export: "MarkdownPreviewPane",
});

export function previewRegistry(options: {
  spaceId(): string | undefined;
  workspace(): WorkspaceEnv | undefined;
  root(tab: Tab): string | null;
}) {
  const [pending, setPending] = createSignal<{
    tabId: number;
    fragment: string;
  }>();
  let navigation = 0;
  async function openFile(path: string, pin = true, fragment?: string) {
    const spaceId = options.spaceId();
    if (!spaceId) return;
    const request = ++navigation;
    setPending(undefined);
    const markdown = isMarkdownPath(path);
    const tabId = await commands.workspaceCommand({
      kind: "openTab",
      tab: markdown
        ? { kind: "markdown", path }
        : { kind: "editor", path, pin },
      spaceId,
      activate: true,
    });
    if (
      markdown &&
      fragment &&
      tabId != null &&
      request === navigation &&
      spaceId === options.spaceId()
    ) {
      setPending({ tabId, fragment });
    }
    return tabId;
  }
  const registry = {
    preview: (props) => (
      <Loading>
        <Preview
          url={props.tab.url}
          focused={props.focused}
          visible={props.visible}
          onUrlChange={(url) =>
            void commands
              .workspaceCommand({
                kind: "setPreviewUrl",
                tabId: props.tab.id,
                url,
              })
              .catch(reportError)
          }
        />
      </Loading>
    ),
    markdown: (props) => (
      <Loading>
        <Markdown
          path={props.tab.path}
          workspace={options.workspace()}
          workspaceRoot={options.root(props.tab)}
          visible={props.visible}
          onSetView={(mode) =>
            void commands
              .workspaceCommand({
                kind: "setMarkdownView",
                tabId: props.tab.id,
                rendered: mode === "rendered",
              })
              .catch(reportError)
          }
          onOpenFile={(path, pin, fragment) =>
            void openFile(path, pin, fragment).catch(reportError)
          }
          scrollToFragment={
            pending()?.tabId === props.tab.id ? pending()?.fragment : null
          }
          onFragmentConsumed={() =>
            setPending((current) =>
              current?.tabId === props.tab.id ? undefined : current,
            )
          }
        />
      </Loading>
    ),
  } satisfies PaneContentRegistry;
  return { registry, openFile };
}
