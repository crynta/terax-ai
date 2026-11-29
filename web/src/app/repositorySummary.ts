import {
  commands,
  type ScmSummary_Serialize,
  type ScmTopics,
  type WorkspaceEnv,
} from "@/core/commands";
import { useStateStreamToken, useTopic } from "@/core/state";
import { createEffect, createMemo, createSignal } from "solid-js";

export function repositorySummary(
  native: boolean,
  cwd: () => string | null,
  env: () => WorkspaceEnv | undefined,
) {
  const token = native ? useStateStreamToken() : () => undefined;
  const [topics, setTopics] = createSignal<ScmTopics | null>(null);
  createEffect(
    () => [cwd(), env(), token()] as const,
    ([path, environment, session]) => {
      let current = true;
      setTopics(null);
      if (path && session) {
        void commands.scmOpen(path, environment ?? null, session).then(
          (next) => {
            if (current) setTopics(next);
          },
          (error) => {
            if (current) console.warn("Could not read Git status", error);
          },
        );
      }
      return () => {
        current = false;
      };
    },
  );
  const summaryTopic = createMemo(() => topics()?.summaryTopic);
  const store = createMemo(() => {
    const topic = summaryTopic();
    return topic
      ? (useTopic(topic) as { value?: ScmSummary_Serialize })
      : undefined;
  });
  return () => store()?.value;
}
