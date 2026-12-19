import { describe, expect, it, vi } from "vitest";
import { type SendIO, sendText } from "./send";

function io(extra: Partial<SendIO> = {}): SendIO {
  return {
    atPrompt: () => false,
    submit: vi.fn(() => true),
    paste: vi.fn(() => true),
    write: vi.fn(() => true),
    ...extra,
  };
}

describe("sendText", () => {
  it("reports a submission the terminal refused", () => {
    const refused = io({ atPrompt: () => true, submit: vi.fn(() => false) });
    expect(sendText(refused, 1, "ls", true)).toBe("refused");
    const taken = io({ atPrompt: () => true });
    expect(sendText(taken, 1, "ls", true)).toBe("sent");
    expect(taken.submit).toHaveBeenCalledWith(1, "ls");
    expect(taken.write).not.toHaveBeenCalled();
  });

  it("types without Enter at a prompt, and pastes several lines with Enter in one write", () => {
    const prompt = io({ atPrompt: () => true });
    expect(sendText(prompt, 1, "ls", false)).toBe("sent");
    expect(prompt.write).toHaveBeenCalledWith(1, "ls");
    const lines = io();
    expect(sendText(lines, 2, "a\nb", true)).toBe("sent");
    expect(lines.paste).toHaveBeenCalledWith(2, "a\nb", true);
    expect(lines.write).not.toHaveBeenCalled();
    expect(sendText(io({ write: () => false }), 3, "x", true)).toBe("refused");
  });

  it("writes live typing deltas as typed input, never as a paste, so DEL deletes", () => {
    for (const atPrompt of [false, true]) {
      const live = io({ atPrompt: () => atPrompt });
      expect(sendText(live, 4, "\x7f\x7f", false)).toBe("sent");
      expect(sendText(live, 4, "gi", false)).toBe("sent");
      expect(live.write).toHaveBeenNthCalledWith(1, 4, "\x7f\x7f");
      expect(live.write).toHaveBeenNthCalledWith(2, 4, "gi");
      expect(live.paste).not.toHaveBeenCalled();
      expect(live.submit).not.toHaveBeenCalled();
    }
  });

  it("refuses with nothing written when the paste and Enter are not taken", () => {
    const full = io({ paste: vi.fn(() => false) });
    expect(sendText(full, 2, "a\nb", true)).toBe("refused");
    expect(full.write).not.toHaveBeenCalled();
    const loose = io();
    expect(sendText(loose, 2, "a\nb", false)).toBe("sent");
    expect(loose.paste).toHaveBeenCalledWith(2, "a\nb", false);
  });
});
