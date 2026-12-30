import type { TerminalColors } from "@/core/commands";
import type { PtyColors } from "@/features/terminal/lib/ptyBridge";

export function wireColors(colors: PtyColors): TerminalColors {
  if (colors.palette.length !== 16)
    throw new RangeError("Expected the 16 ANSI terminal colors.");
  return {
    foreground: [...colors.foreground],
    background: [...colors.background],
    cursor: [...colors.cursor],
    palette: colors.palette.map((rgb) => [...rgb]) as TerminalColors["palette"],
  };
}
