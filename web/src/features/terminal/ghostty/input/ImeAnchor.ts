export type AnchorRect = {
  readonly left: number;
  readonly top: number;
  readonly width: number;
  readonly height: number;
};

type AnchorStyle = Pick<
  CSSStyleDeclaration,
  "left" | "top" | "width" | "height" | "lineHeight"
>;

/**
 * The IME candidate window follows the input element, which otherwise rests in
 * the pane's corner. It is moved onto the cursor cell when a composition starts
 * and put back when it ends. The position is read once: a program that keeps
 * repainting while the user composes (Codex, Claude Code) moves the cursor
 * constantly, and a candidate window that follows it jumps under the user's
 * eyes.
 */
export class ImeAnchor {
  private saved: AnchorStyle | null = null;

  private preview: HTMLSpanElement | null = null;

  constructor(
    private readonly input: HTMLTextAreaElement,
    private readonly cursorCell: () => AnchorRect | null,
    private readonly font?: () => string,
  ) {}

  begin(): void {
    if (this.saved) return;
    const rect = this.cursorCell();
    if (!rect) return;
    const { style } = this.input;
    this.saved = {
      left: style.left,
      top: style.top,
      width: style.width,
      height: style.height,
      lineHeight: style.lineHeight,
    };
    style.left = `${rect.left}px`;
    style.top = `${rect.top}px`;
    style.width = `${rect.width}px`;
    style.height = `${rect.height}px`;
    style.lineHeight = `${rect.height}px`;
  }

  // Mirror only the IME's marked text. The hidden field may also contain a
  // selected placeholder and its value and selection belong to the webview.
  update(text: string): void {
    const { input } = this;
    if (!this.saved || !input.parentElement) return;
    if (!this.preview) {
      if (!text) return;
      const preview = input.ownerDocument.createElement("span");
      preview.setAttribute("aria-hidden", "true");
      const { left, top, lineHeight } = input.style;
      const room = input.parentElement.clientWidth - parseFloat(left);
      Object.assign(preview.style, {
        position: "absolute",
        pointerEvents: "none",
        zIndex: "9",
        left,
        top,
        font: this.font?.() ?? "inherit",
        lineHeight,
        color: "var(--terminal-foreground)",
        background: "var(--terminal-background)",
        whiteSpace: "pre",
        display: "flex",
        justifyContent: "flex-end",
        textDecoration: "underline",
        width: "max-content",
        maxWidth: "100%",
        overflow: "hidden",
        transform: `translateX(min(0px, calc(${room}px - 100%)))`,
      });
      input.after(preview);
      this.preview = preview;
    }
    this.preview.textContent = text;
  }

  end(): void {
    this.preview?.remove();
    this.preview = null;
    const saved = this.saved;
    if (!saved) return;
    this.saved = null;
    const { style } = this.input;
    style.left = saved.left;
    style.top = saved.top;
    style.width = saved.width;
    style.height = saved.height;
    style.lineHeight = saved.lineHeight;
  }
}
