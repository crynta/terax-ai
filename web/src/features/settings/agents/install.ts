import { IS_WINDOWS } from "@/core/platform";

/** The commands of the agents' own documentation. */
export const INSTALL = {
  claude: {
    install: IS_WINDOWS
      ? "irm https://claude.ai/install.ps1 | iex"
      : "curl -fsSL https://claude.ai/install.sh | bash",
    update: "claude update",
    docs: "https://code.claude.com/docs/en/setup",
  },
  codex: {
    install: IS_WINDOWS
      ? "npm install -g @openai/codex"
      : "curl -fsSL https://chatgpt.com/codex/install.sh | sh",
    update: IS_WINDOWS
      ? "npm install -g @openai/codex@latest"
      : "curl -fsSL https://chatgpt.com/codex/install.sh | sh",
    docs: "https://learn.chatgpt.com/docs/codex/cli",
  },
} as const;
