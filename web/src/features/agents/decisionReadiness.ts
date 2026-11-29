import { commands } from "@/core/commands";
import { createReadinessQueue } from "@shared/modules/control/lib/readiness";
import { createEffect, onCleanup } from "solid-js";

export function createAgentDecisionReadiness(available: () => boolean) {
  const update = createReadinessQueue(commands.agentDecisionsReady);
  let announced = false;

  function publish(ready: boolean) {
    if (ready === announced) return;
    announced = ready;
    void update(ready).catch(console.error);
  }

  createEffect(available, publish);
  onCleanup(() => publish(false));
}
