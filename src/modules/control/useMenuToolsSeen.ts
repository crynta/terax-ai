import { invoke } from "@tauri-apps/api/core";
import { useEffect } from "react";
import { subscribeTurnSeen } from "@/modules/agent-list/registryStore";
import { leafIdForPty } from "@/modules/terminal";

/**
 * Tells MenuTools when the user has seen an agent's finished turn, the same
 * moment the sidebar stops showing it as Done, so MenuTools checks it too.
 * MenuTools tracks agents on its own; this is the only thing Terax adds. One
 * local socket line per seen turn; nothing when MenuTools is not running.
 */
export function useMenuToolsSeen(): void {
  useEffect(
    () =>
      subscribeTurnSeen((ptyId) => {
        const leafId = leafIdForPty(ptyId);
        if (leafId === null) return;
        void invoke("menutools_pane_seen", { leafId }).catch(() => {});
      }),
    [],
  );
}
