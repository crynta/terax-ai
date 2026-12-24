import {
  commands,
  type ScmSummary_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { useStateStreamToken, useTopic } from "@/core/state";
import { createEffect, createMemo, createSignal } from "solid-js";

/**
 * Branch and changed lines of the folder on screen. The Git panel can look at
 * another repository, so this never depends on it.
 */
export function folderChanges(options: {
  native: boolean;
  folder(): string | null | undefined;
  env(): WorkspaceEnv | undefined;
}) {
  const token = options.native ? useStateStreamToken() : () => undefined;
  const [topic, setTopic] = createSignal<string>();
  const folder = createMemo(options.folder);
  createEffect(
    () => [folder(), options.env(), token()] as const,
    ([folder, env, session]) => {
      let current = true;
      const show = (topic?: string) => {
        if (current) setTopic(topic);
      };
      if (!folder || !session) show();
      // Until this is known the last folder stays, so nothing blinks.
      else
        void commands.scmOpen(folder, env ?? null, session).then(
          (found) => show(found?.summaryTopic),
          () => show(),
        );
      return () => {
        current = false;
      };
    },
  );
  const store = createMemo(() => {
    const name = topic();
    return name
      ? (useTopic(name) as { value?: ScmSummary_Serialize })
      : undefined;
  });
  return () => store()?.value;
}
