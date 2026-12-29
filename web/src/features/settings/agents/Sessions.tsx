import type { OpenSession_Serialize } from "@/core/settingsBindings";
import { For, Show } from "solid-js";
import { CopyCommand } from "./CopyCommand";
import { BACKGROUND_RESTART, restartText, type SetupAgent } from "./state";

/** Sessions that started before the setup do not have it. */
export function Sessions(props: {
  agent: SetupAgent;
  sessions: readonly OpenSession_Serialize[];
}) {
  return (
    <div class="flex flex-col gap-2.5">
      <Show when={props.sessions.some((session) => session.ptyId !== null)}>
        <p class="max-w-[58ch] text-[12px] leading-relaxed text-muted-foreground">
          {restartText(props.agent)}
        </p>
      </Show>
      <For each={props.sessions}>
        {(session) => (
          <div class="flex flex-col gap-1.5">
            <p class="text-[12px] break-words">
              {session.title}
              <Show when={session.cwd}>
                <span class="break-all text-muted-foreground">
                  {" "}
                  in {session.cwd}
                </span>
              </Show>
            </p>
            <Show when={session.ptyId === null}>
              <p class="text-[11.5px] text-muted-foreground">
                {BACKGROUND_RESTART}
              </p>
            </Show>
            <CopyCommand command={session.command} />
            <Show when={!session.exact}>
              <p class="text-[11.5px] text-muted-foreground">
                Choose this session in the list that opens.
              </p>
            </Show>
          </div>
        )}
      </For>
    </div>
  );
}
