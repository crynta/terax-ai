import { menuRow, menuSeparator } from "@/ui/menuStyles";
import { commands, type WorkspaceEnv, type WslDistro } from "@/core/commands";
import { LazyDropdown } from "@/ui/lazy-dropdown";
import { Icon } from "@/ui/Icon";
import { Refresh01Icon, ServerStack03Icon } from "@hugeicons/core-free-icons";
import { createSignal, For, onCleanup, Show } from "solid-js";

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
    <LazyDropdown
      label="Workspace environment"
      class="min-w-48"
      onOpen={() => {
        if (!distros().length) void refresh();
      }}
      trigger={(bindings) => (
        <button
          {...bindings}
          type="button"
          title="Workspace environment"
          aria-label="Workspace environment"
          class="flex h-6 shrink-0 items-center gap-1 rounded-sm px-1.5 text-[11px] text-muted-foreground outline-none hover:bg-accent hover:text-foreground focus-visible:bg-accent aria-expanded:bg-accent aria-expanded:text-foreground"
        >
          <Icon icon={ServerStack03Icon} size={13} strokeWidth={1.75} />
          <span class="max-w-28 truncate">{label()}</span>
        </button>
      )}
    >
      {(close, DropdownItem) => {
        const select = (environment: WorkspaceEnv) => {
          close();
          props.onSelect(environment);
        };
        return (
          <>
            <DropdownItem
              as="button"
              type="button"
              class={menuRow}
              onSelect={() => select({ kind: "local" })}
            >
              Windows Local
            </DropdownItem>
            <div role="separator" class={menuSeparator} />
            <Show
              when={distros().length}
              fallback={
                <DropdownItem
                  as="button"
                  type="button"
                  disabled
                  class={menuRow}
                >
                  {loading()
                    ? "Loading WSL distros..."
                    : error()
                      ? "WSL unavailable"
                      : "No WSL distros found"}
                </DropdownItem>
              }
            >
              <For each={distros()}>
                {(distro) => (
                  <DropdownItem
                    as="button"
                    type="button"
                    class={menuRow}
                    onSelect={() =>
                      select({ kind: "wsl", distro: distro.name })
                    }
                  >
                    WSL: {distro.name}
                  </DropdownItem>
                )}
              </For>
            </Show>
            <div role="separator" class={menuSeparator} />
            <DropdownItem
              as="button"
              type="button"
              class={menuRow}
              onSelect={() => void refresh()}
              disabled={loading()}
            >
              <Icon icon={Refresh01Icon} size={13} strokeWidth={1.75} /> Refresh
            </DropdownItem>
          </>
        );
      }}
    </LazyDropdown>
  );
}
