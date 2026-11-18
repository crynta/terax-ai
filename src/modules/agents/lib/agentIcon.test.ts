import { describe, expect, it } from "vitest";
import { agentIconKey } from "@/modules/agents/lib/agentIcon";

describe("agentIconKey", () => {
  it("gives every detected terminal agent its own mark", () => {
    for (const agent of [
      "claude",
      "codex",
      "antigravity",
      "pi",
      "opencode",
      "grok",
      "cursor",
      "gemini",
      "qwen",
      "copilot",
      "kimi",
    ]) {
      expect(agentIconKey(agent)).toBe(agent);
    }
  });

  it("maps Cursor command names and loose labels", () => {
    expect(agentIconKey("cursor-agent")).toBe("cursor");
    expect(agentIconKey("agent")).toBe("cursor");
    expect(agentIconKey("Claude Code")).toBe("claude");
    expect(agentIconKey("gpt-5")).toBe("codex");
    expect(agentIconKey("Terax agent")).toBe("terax");
  });

  it("falls back for unknown names, including object keys", () => {
    expect(agentIconKey("constructor")).toBe("");
    expect(agentIconKey("toString")).toBe("");
    expect(agentIconKey("something-else")).toBe("");
    expect(agentIconKey("aider")).toBe("");
  });
});
