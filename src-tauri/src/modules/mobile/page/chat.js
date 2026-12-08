"use strict";
// Pure helpers for the chat view: the Markdown an agent writes, read into plain blocks and inline
// pieces. No DOM and no HTML: the page builds elements from this, so nothing is ever injected.
(function (root) {
  const FENCE = /^\s*(```+|~~~+)\s*([\w+#.-]*)\s*$/;
  const HEADING = /^(#{1,6})\s+(.*)$/;
  const BULLET = /^(\s*)[-*+]\s+(.*)$/;
  const NUMBERED = /^(\s*)(\d{1,4})[.)]\s+(.*)$/;
  const QUOTE = /^\s*>\s?(.*)$/;
  const RULE = /^\s*([-*_])(\s*\1){2,}\s*$/;
  const TABLE = /^\s*\|.*\|\s*$/;
  const INLINE = /`([^`\n]+)`|\*\*([^*\n]+)\*\*|__([^_\n]+)__|\*([^*\s\n](?:[^*\n]*[^*\s\n])?)\*|\[([^\]\n]+)\]\((https?:\/\/[^\s)]+)\)/g;
  const MAX_BLOCKS = 400;

  /** Inline pieces: `{ t: "text" | "code" | "bold" | "italic" | "link", v, href? }`. */
  function inline(text) {
    const out = [];
    let at = 0;
    INLINE.lastIndex = 0;
    for (let match = INLINE.exec(text); match; match = INLINE.exec(text)) {
      if (match.index > at) out.push({ t: "text", v: text.slice(at, match.index) });
      if (match[1] !== undefined) out.push({ t: "code", v: match[1] });
      else if (match[2] !== undefined) out.push({ t: "bold", v: match[2] });
      else if (match[3] !== undefined) out.push({ t: "bold", v: match[3] });
      else if (match[4] !== undefined) out.push({ t: "italic", v: match[4] });
      else out.push({ t: "link", v: match[5], href: match[6] });
      at = match.index + match[0].length;
    }
    if (at < text.length) out.push({ t: "text", v: text.slice(at) });
    return out;
  }

  /**
   * Blocks: `code` (lang, text), `heading` (level, inline), `list` (ordered, start, items of
   * inline), `quote` (inline), `table` (text, shown as is), `rule`, `para` (inline). Paragraph lines
   * are joined with spaces, as Markdown does.
   */
  function blocks(text) {
    const lines = String(text).replace(/\r\n?/g, "\n").split("\n");
    const out = [];
    let para = [];
    let list = null;
    const flush = () => {
      if (para.length > 0) out.push({ type: "para", inline: inline(para.join(" ")) });
      para = [];
      if (list) out.push(list);
      list = null;
    };
    for (let i = 0; i < lines.length && out.length < MAX_BLOCKS; i += 1) {
      const line = lines[i];
      const fence = FENCE.exec(line);
      if (fence) {
        flush();
        const close = fence[1][0];
        const code = [];
        i += 1;
        while (i < lines.length && !new RegExp(`^\\s*\\${close}{${fence[1].length},}\\s*$`).test(lines[i])) {
          code.push(lines[i]);
          i += 1;
        }
        out.push({ type: "code", lang: fence[2] || "", text: code.join("\n") });
        continue;
      }
      if (!line.trim()) {
        flush();
        continue;
      }
      if (TABLE.test(line)) {
        flush();
        const rows = [line];
        while (i + 1 < lines.length && TABLE.test(lines[i + 1])) rows.push(lines[++i]);
        out.push({ type: "table", text: rows.join("\n") });
        continue;
      }
      if (RULE.test(line) && para.length === 0) {
        flush();
        out.push({ type: "rule" });
        continue;
      }
      const heading = HEADING.exec(line);
      if (heading) {
        flush();
        out.push({ type: "heading", level: heading[1].length, inline: inline(heading[2].replace(/\s+#+\s*$/, "")) });
        continue;
      }
      const bullet = BULLET.exec(line);
      const numbered = bullet ? null : NUMBERED.exec(line);
      if (bullet || numbered) {
        const ordered = Boolean(numbered);
        if (para.length > 0 || (list && list.ordered !== ordered)) flush();
        if (!list) list = { type: "list", ordered, start: ordered ? Number(numbered[2]) : 1, items: [] };
        list.items.push({ depth: Math.min(3, Math.floor((bullet ?? numbered)[1].length / 2)), inline: inline(bullet ? bullet[2] : numbered[3]) });
        continue;
      }
      const quote = QUOTE.exec(line);
      if (quote) {
        flush();
        const quoted = [quote[1]];
        while (i + 1 < lines.length && QUOTE.test(lines[i + 1])) quoted.push(QUOTE.exec(lines[++i])[1]);
        out.push({ type: "quote", inline: inline(quoted.join(" ")) });
        continue;
      }
      // A line indented under a list item continues that item.
      if (list && /^\s{2,}\S/.test(line)) {
        const item = list.items[list.items.length - 1];
        item.inline = item.inline.concat({ t: "text", v: " " }, inline(line.trim()));
        continue;
      }
      if (list) flush();
      para.push(line.trim());
    }
    flush();
    return out;
  }

  root.TeraxChat = { blocks, inline };
})(globalThis);
