import {
  AiBrowserIcon,
  ChatGptIcon,
  ClaudeIcon,
  CodeIcon,
  CopilotIcon,
  GoogleGeminiIcon,
  Grok02Icon,
  KimiAiIcon,
  QwenIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon, type IconSvgElement } from "@hugeicons/react";

type MarkProps = { size: number; className?: string };

// Pi mark, from github.com/earendil-works pi-website logo.svg (MIT).
function PiIcon({ size, className }: MarkProps) {
  return (
    <svg
      viewBox="0 0 800 800"
      width={size}
      height={size}
      className={className}
      aria-hidden="true"
    >
      <path
        fill="currentColor"
        fillRule="evenodd"
        d="M165.29 165.29H517.36V400H400V517.36H282.65V634.72H165.29ZM282.65 282.65V400H400V282.65Z"
      />
      <path fill="currentColor" d="M517.36 400H634.72V634.72H517.36Z" />
    </svg>
  );
}

// Monochrome isometric cube in the spirit of Cursor's mark; hugeicons has none.
function CursorIcon({ size, className }: MarkProps) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={size}
      height={size}
      className={className}
      aria-hidden="true"
    >
      <path
        fill="currentColor"
        fillOpacity={0.35}
        d="M12 2.2 20.5 7.1v9.8L12 21.8 3.5 16.9V7.1Z"
      />
      <path fill="currentColor" d="M3.5 7.1h17L12 21.8Z" />
      <path
        fill="none"
        stroke="currentColor"
        strokeWidth={1.5}
        strokeLinejoin="round"
        d="M12 2.2 20.5 7.1v9.8L12 21.8 3.5 16.9V7.1Z"
      />
    </svg>
  );
}

const ICONS = new Map<string, IconSvgElement>([
  ["claude", ClaudeIcon],
  ["codex", ChatGptIcon],
  ["antigravity", GoogleGeminiIcon],
  ["agy", GoogleGeminiIcon],
  ["gemini", GoogleGeminiIcon],
  ["opencode", CodeIcon],
  ["grok", Grok02Icon],
  ["qwen", QwenIcon],
  ["copilot", CopilotIcon],
  ["kimi", KimiAiIcon],
]);

export function agentIconKey(agent: string): string {
  const a = agent.toLowerCase();
  if (a === "agent" || a.startsWith("cursor")) return "cursor";
  if (ICONS.has(a) || a === "pi" || a === "terax") return a;
  if (a.includes("claude")) return "claude";
  if (a.includes("gemini")) return "gemini";
  if (a.includes("codex") || a.includes("gpt") || a.includes("openai"))
    return "codex";
  if (a.includes("terax")) return "terax";
  return "";
}

export function AgentIcon({
  agent,
  size = 15,
  className,
}: {
  agent: string;
  size?: number;
  className?: string;
}) {
  const key = agentIconKey(agent);
  if (key === "pi") return <PiIcon size={size} className={className} />;
  if (key === "cursor") return <CursorIcon size={size} className={className} />;
  if (key === "terax") {
    return (
      <img
        src="/logo.png"
        alt=""
        width={size}
        height={size}
        className={className}
        style={{ width: size, height: size }}
      />
    );
  }
  return (
    <HugeiconsIcon
      icon={ICONS.get(key) ?? AiBrowserIcon}
      size={size}
      strokeWidth={1.75}
      className={className}
    />
  );
}
