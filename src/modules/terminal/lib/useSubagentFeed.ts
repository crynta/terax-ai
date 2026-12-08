import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

/** One entry of a sub-agent's transcript, as `agent_subagent_chat` returns it. */
export type FeedItem =
  | { role: "user"; text: string }
  | { role: "assistant"; text: string }
  | {
      role: "tool";
      name: string;
      summary: string;
      result?: string;
      error: boolean;
    }
  | { role: "command"; text: string }
  | { role: "notice"; text: string };

export type SubagentMeta = { description?: string; model?: string };

type Reply = {
  meta?: SubagentMeta;
  available: boolean;
  unchanged?: boolean;
  version?: string;
  items?: FeedItem[];
  truncated?: boolean;
};

const POLL_MS = 1000;

/**
 * A sub-agent's transcript, read while its card is on screen: every second
 * while it runs, once more when it ends, never while hidden. `task` is the
 * prompt it was given, kept once seen because the tail can drop it later.
 */
export function useSubagentFeed(
  leafId: number,
  agentId: string,
  running: boolean,
  active: boolean,
): { items: FeedItem[]; task: string | null; meta: SubagentMeta } {
  const [items, setItems] = useState<FeedItem[]>([]);
  const [meta, setMeta] = useState<SubagentMeta>({});
  const [task, setTask] = useState<string | null>(null);

  useEffect(() => {
    if (!active) return;
    let cancelled = false;
    let version: string | undefined;
    let inFlight = false;
    const load = async () => {
      if (inFlight) return;
      inFlight = true;
      try {
        const reply = await invoke<Reply>("agent_subagent_chat", {
          pane: leafId,
          agentId,
          since: version,
        });
        if (cancelled || !reply.available || reply.unchanged) return;
        version = reply.version;
        const next = reply.items ?? [];
        setItems(next);
        if (reply.meta) setMeta(reply.meta);
        const first = next[0];
        if (!reply.truncated && first?.role === "user") {
          setTask((current) => current ?? first.text);
        }
      } catch {
        // A pane that closed or a transcript not written yet: try again later.
      } finally {
        inFlight = false;
      }
    };
    void load();
    if (!running) {
      return () => {
        cancelled = true;
      };
    }
    const timer = window.setInterval(() => void load(), POLL_MS);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [leafId, agentId, running, active]);

  return { items, task, meta };
}
