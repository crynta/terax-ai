const LABELS: Record<string, string> = {
  claude: "Claude Code",
  codex: "Codex",
  antigravity: "Antigravity",
  agy: "Antigravity",
  pi: "Pi",
  opencode: "OpenCode",
  grok: "Grok",
  cursor: "Cursor",
  gemini: "Gemini CLI",
  qwen: "Qwen Code",
  copilot: "Copilot",
  kimi: "Kimi",
  amp: "Amp",
  aider: "Aider",
  crush: "Crush",
  droid: "Droid",
  goose: "Goose",
  kiro: "Kiro",
  terax: "Terax",
};

export function displayAgent(agent: string): string {
  if (!agent) return "Agent";
  return (
    LABELS[agent.toLowerCase()] ??
    agent.charAt(0).toUpperCase() + agent.slice(1)
  );
}
