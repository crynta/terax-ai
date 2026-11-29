import { commands, type WorkspaceEnv, type WslDistro } from "@/core/commands";
import { ChromePopover } from "@/features/header/ChromePopover";
import { Icon } from "@/ui/Icon";
import { Refresh01Icon, ServerStack03Icon } from "@hugeicons/core-free-icons";
import { createSignal, For, onCleanup, Show } from "solid-js";

const itemClass =
  "flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-sm outline-none hover:bg-accent focus-visible:bg-accent";

export function WorkspaceEnvSelector(props: {
  environment?: WorkspaceEnv | null;
  onSelect: (env: WorkspaceEnv) => void;
}) {
  const [distros, setDistros] = createSignal<WslDistro[]>([]);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal(false);
  let active = true;
  onCleanup(() => {
    active = false;
  });

  async function refresh() {
    if (loading()) return;
    setLoading(true);
    setError(false);
    try {
      const next = await commands.wslListDistros();
      if (active) setDistros(next);
    } catch {
      if (active) setError(true);
    } finally {
      if (active) setLoading(false);
    }
  }
  const label = () => {
    const environment = props.environment;
    return environment?.kind === "wsl"
      ? `WSL: ${environment.distro}`
      : "Windows";
  };

  return (
    <ChromePopover
      label="Workspace environment"
      side="top"
      menu
      class="min-w-48 p-1"
      onOpen={() => {
        if (!distros().length) void refresh();
      }}
      trigger={(trigger) => (
        <button
          type="button"
          title="Workspace environment"
          aria-label="Workspace environment"
          aria-haspopup="menu"
          aria-expanded={trigger.open() ? "true" : "false"}
          aria-controls={trigger.open() ? trigger.id : undefined}
          class="flex h-6 shrink-0 items-center gap-1 rounded-sm px-1.5 text-[11px] text-muted-foreground outline-none hover:bg-accent hover:text-foreground focus-visible:bg-accent aria-expanded:bg-accent aria-expanded:text-foreground"
          onClick={trigger.toggle}
        >
          <Icon icon={ServerStack03Icon} size={13} strokeWidth={1.75} />
          <span class="max-w-28 truncate">{label()}</span>
        </button>
      )}
    >
      {(close) => {
        const select = (environment: WorkspaceEnv) => {
          close();
          props.onSelect(environment);
        };
        return (
          <>
            <button
              type="button"
              role="menuitem"
              class={itemClass}
              onClick={() => select({ kind: "local" })}
            >
              Windows Local
            </button>
            <hr class="-mx-1 my-1 border-border" />
            <Show
              when={distros().length}
              fallback={
                <div
                  role="status"
                  class="px-2 py-1.5 text-sm text-muted-foreground"
                >
                  {loading()
                    ? "Loading WSL distros..."
                    : error()
                      ? "WSL unavailable"
                      : "No WSL distros found"}
                </div>
              }
            >
              <For each={distros()}>
                {(distro) => (
                  <button
                    type="button"
                    role="menuitem"
                    class={itemClass}
                    onClick={() => select({ kind: "wsl", distro: distro.name })}
                  >
                    WSL: {distro.name}
                  </button>
                )}
              </For>
            </Show>
            <hr class="-mx-1 my-1 border-border" />
            <button
              type="button"
              role="menuitem"
              class={itemClass}
              onClick={() => void refresh()}
              disabled={loading()}
            >
              <Icon icon={Refresh01Icon} size={13} strokeWidth={1.75} /> Refresh
            </button>
          </>
        );
      }}
    </ChromePopover>
  );
}
