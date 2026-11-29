import {
  clearAgentActivity,
  ensureAgentActivityListener,
} from "@/modules/terminal/lib/agentActivity";
import { currentWorkspaceEnv } from "@/modules/workspace";
import { toast } from "sonner";
import { createPtyBridge } from "./ptyBridge";

export { ptyTransportDiagnostics } from "./ptyBridge";

const ids = new WeakMap<() => void, string | number>();

export const openPty = createPtyBridge({
  getWorkspace: currentWorkspaceEnv,
  ensureAgentActivity: ensureAgentActivityListener,
  clearAgentActivity,
  showOutputPaused(status, retry, dismissPrevious) {
    const id = toast.error("Terminal output paused", {
      id: dismissPrevious && ids.get(dismissPrevious),
      duration: Number.POSITIVE_INFINITY,
      description:
        status === "failed"
          ? "The terminal could not process output. Reopen this terminal to recover."
          : "Waiting for the terminal connection. Delivery will resume automatically.",
      action:
        status === "failed" ? undefined : { label: "Retry", onClick: retry },
    });
    const dismiss = () => toast.dismiss(id);
    ids.set(dismiss, id);
    return dismiss;
  },
});
