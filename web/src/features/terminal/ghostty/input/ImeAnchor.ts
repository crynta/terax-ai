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
    const { left, top, width, height, lineHeight } = this.input.style;
    if (this.pin()) this.saved = { left, top, width, height, lineHeight };
  }

  /** After a resize or a new font the old place is wrong for both. */
  refresh(): void {
    if (this.saved && this.pin()) this.place();
  }

  private pin(): boolean {
    const rect = this.cursorCell();
    if (!rect) return false;
    const { style } = this.input;
    style.left = `${rect.left}px`;
    style.top = `${rect.top}px`;
    style.width = `${rect.width}px`;
    style.height = `${rect.height}px`;
    style.lineHeight = `${rect.height}px`;
    return true;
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
      Object.assign(preview.style, {
        position: "absolute",
        pointerEvents: "none",
        zIndex: "9",
        color: "var(--terminal-foreground)",
        background: "var(--terminal-background)",
        whiteSpace: "pre",
        display: "flex",
        justifyContent: "flex-end",
        textDecoration: "underline",
        width: "max-content",
        maxWidth: "100%",
        overflow: "hidden",
      });
      input.after(preview);
      this.preview = preview;
      this.place();
    }
    this.preview.textContent = text;
  }

  private place(): void {
    const { input, preview } = this;
    if (!preview || !input.parentElement) return;
    const { left, top, lineHeight } = input.style;
    const room = input.parentElement.clientWidth - parseFloat(left);
    Object.assign(preview.style, {
      left,
      top,
      font: this.font?.() ?? "inherit",
      lineHeight,
      transform: `translateX(min(0px, calc(${room}px - 100%)))`,
    });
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
