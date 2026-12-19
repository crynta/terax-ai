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

  // Text sizes in px for S, M and L. Monospace runs wider, so it gets a step less to keep a line
  // near 46 characters on a phone; code and tool output sit a step below the prose.
  const SIZES = { mono: { s: 12, m: 13, l: 14.5 }, prose: { s: 14, m: 15.5, l: 17 } };
  const MONO_FONTS = ["terminal", "jetbrains"];

  /** The chat's type for a font and size choice: `{ mono, size, code, line }` (px and ratio). */
  function chatType(font, size) {
    const mono = MONO_FONTS.includes(font);
    const pick = size === "s" || size === "l" ? size : "m";
    const body = (mono ? SIZES.mono : SIZES.prose)[pick];
    const code = mono ? body - 1 : Math.round((body * 0.84) * 2) / 2;
    return { mono, size: body, code, line: font === "serif" ? 1.62 : 1.55 };
  }

  const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

  /** When a prompt was written, in the phone's time: "14:32" today, else "Dec 17, 14:32". */
  function turnTime(at, now) {
    if (typeof at !== "string" || at === "") return "";
    const when = new Date(at);
    if (Number.isNaN(when.getTime())) return "";
    const clock = `${String(when.getHours()).padStart(2, "0")}:${String(when.getMinutes()).padStart(2, "0")}`;
    // Not `instanceof Date`: a Date from another realm (a test, a frame) would fall back to the clock.
    const today = now && typeof now.getTime === "function" ? new Date(now.getTime()) : new Date();
    const sameDay =
      when.getFullYear() === today.getFullYear() && when.getMonth() === today.getMonth() && when.getDate() === today.getDate();
    if (sameDay) return clock;
    const year = when.getFullYear() === today.getFullYear() ? "" : ` ${when.getFullYear()}`;
    return `${MONTHS[when.getMonth()]} ${when.getDate()}${year}, ${clock}`;
  }

  // Tools whose output is a file or page dump: the terminal shows them folded, and so does the chat.
  const QUIET = ["Read", "NotebookRead"];
  const ONE_LINE = ["Edit", "MultiEdit", "Write", "NotebookEdit", "Grep", "Glob", "WebFetch", "WebSearch", "ToolSearch", "Skill"];
  // Tools that answer in prose, which wraps when opened instead of scrolling sideways.
  const PROSE = ["Task", "Agent", "WebFetch", "WebSearch", "AskUserQuestion", "ExitPlanMode"];

  /**
   * A tool row: its label (an MCP tool by its own name, with the server beside it), the argument
   * shown after it, how much output shows before "more", and whether the output is prose:
   * `{ name, server, arg, preview, more, lines, wrap }`. Errors always show a few lines; TodoWrite's
   * fixed acknowledgement shows none.
   */
  function toolView(item) {
    const raw = typeof item?.name === "string" ? item.name : "";
    const mcp = /^mcp__(.+?)__(.+)$/.exec(raw);
    const name = mcp ? mcp[2] : raw;
    const server = mcp ? mcp[1] : "";
    let arg = typeof item?.summary === "string" ? item.summary : "";
    if (raw === "TodoWrite") arg = "";
    const result = typeof item?.result === "string" && (raw !== "TodoWrite" || item.error) ? item.result.replace(/\s+$/, "") : "";
    const lines = result ? result.split("\n") : [];
    const keep = item?.error ? 4 : QUIET.includes(raw) ? 0 : ONE_LINE.includes(raw) ? 1 : 3;
    // The first `keep` lines that are not blank; folding a single line behind a button would hide
    // as much as it saves, so a last one joins them.
    const preview = [];
    let used = 0;
    while (used < lines.length && preview.length < keep) {
      if (lines[used].trim()) preview.push(lines[used]);
      used += 1;
    }
    const rest = lines.slice(used).filter((line) => line.trim());
    if (rest.length === 1) {
      preview.push(rest[0]);
      used = lines.length;
    }
    return {
      name: name || raw,
      server,
      arg,
      preview,
      more: rest.length > 1 ? lines.length - used : 0,
      lines: lines.length,
      wrap: Boolean(item?.error) || PROSE.includes(raw),
    };
  }

  /** The text that decides whether an item's element can be reused. */
  function itemKey(item) {
    if (!item || typeof item !== "object") return "";
    return [item.role, item.at ?? "", item.text ?? "", item.name ?? "", item.summary ?? "", item.result ?? "", item.error ? 1 : 0].join("\u0000");
  }

  /**
   * How a list of item keys moves to the next one: drop `drop` from the front (the oldest items
   * leave once the transcript passes its cap), keep the `keep` after them, rebuild the rest.
   */
  function reuse(before, after) {
    let drop = 0;
    if (before.length > 0 && after.length > 0 && before[0] !== after[0]) {
      const at = before.indexOf(after[0]);
      drop = at < 0 ? before.length : at;
    }
    let keep = 0;
    while (drop + keep < before.length && keep < after.length && before[drop + keep] === after[keep]) keep += 1;
    return { drop, keep };
  }

  /** Whether a block of text is long enough to fold behind "Show more". */
  function long(text, lines, chars) {
    if (typeof text !== "string") return false;
    if (text.length > chars) return true;
    let count = 1;
    for (let i = text.indexOf("\n"); i >= 0; i = text.indexOf("\n", i + 1)) {
      count += 1;
      if (count > lines) return true;
    }
    return false;
  }

  root.TeraxChat = { blocks, inline, chatType, turnTime, toolView, itemKey, reuse, long };
})(globalThis);
