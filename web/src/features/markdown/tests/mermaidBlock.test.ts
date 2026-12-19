import { describe, expect, it, vi } from "vitest";

const render = vi.fn();
vi.mock("mermaid", () => ({ default: { initialize: vi.fn(), render } }));

const { mermaidBlock } = await import("../mermaidBlock");
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("mermaidBlock", () => {
  it("shows the source, then swaps in the SVG", async () => {
    render.mockResolvedValue({ svg: "<svg data-ok></svg>" });
    const card = mermaidBlock("graph TD; A-->B", new AbortController().signal);
    expect(card.textContent).toBe("graph TD; A-->B");
    await settle();
    expect(card.querySelector("svg[data-ok]")).not.toBeNull();
  });

  it("keeps the source and reports a syntax error", async () => {
    render.mockRejectedValue(new Error("Parse error"));
    const card = mermaidBlock("nope", new AbortController().signal);
    await settle();
    expect(card.textContent).toContain("Mermaid error: Parse error");
    expect(card.querySelector("pre")?.textContent).toBe("nope");
  });

  it("does not touch the card after abort", async () => {
    render.mockResolvedValue({ svg: "<svg></svg>" });
    const controller = new AbortController();
    const card = mermaidBlock("graph TD; A-->B", controller.signal);
    controller.abort();
    await settle();
    expect(card.querySelector("svg")).toBeNull();
  });
});
