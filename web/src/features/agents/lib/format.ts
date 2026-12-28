const LABELS: Record<string, string> = {
  claude: "Claude Code",
  codex: "Codex",
  gemini: "Gemini",
  agy: "Antigravity",
  pi: "Pi",
  opencode: "OpenCode",
  grok: "Grok",
  terax: "Terax",
};

export function displayAgent(agent: string): string {
  if (!agent) return "Agent";
  return (
    LABELS[agent.toLowerCase()] ??
    agent.charAt(0).toUpperCase() + agent.slice(1)
  );
}

/** "Claude", where space is short. */
export const shortAgent = (agent: string) => displayAgent(agent).split(" ")[0];

/**
 * Hooks cut each string in a tool's input on its own and mark it with "…", so
 * the mark can sit anywhere. An input that is too large arrives empty.
 */
export const isCut = (preview: string) => !preview || preview.includes("…");
