"use strict";
// Pure helpers for the terminal view: light highlighting, the answer choices of an agent's
// question and the split panes of the terminal list. No DOM, so they run the same in tests.
(function (root) {
  const BOX_EDGE = /^\s*[│┃|]\s?|\s?[│┃|]\s*$/g;
  // A menu line: an optional pointer, a number, a multi-select checkbox, then the label.
  // "❯ 1. Yes", "  2) No", "  3. [✔] Linux". Group 1 runs up to where the label starts.
  const OPTION = /^(\s*(?:([❯›>▸▶➤])\s*)?(\d{1,2})[.)]\s+(?:\[([ ✔✓xX])\]\s+)?)(\S.*?)\s*$/;
  // Claude's question menus also have unnumbered rows the pointer can rest on.
  const ACTION = /^(\s*(?:([❯›>▸▶➤])\s*)?)(Next|Submit|Chat about this)\s*$/;
  const TYPED = /^type something\.?$/i;
  const MENU_HINT = /Enter to (?:select|confirm)|to navigate/;
  // The pointer of a menu without numbers; group 1 runs up to where the label starts.
  const PLAIN_POINTER = /^(\s*[❯›>▸▶➤]\s+)\S/;
  const MAX_PLAIN = 12;
  // An option preview drawn to the right of the list, after a wide gap, and its box lines.
  const PREVIEW_GAP = /\s{4,}\S.*$/;
  const PREVIEW_LINE = /^[┌└├╭╰│┃|+]/;
  // Questions with a description under each option run long; option 1 must stay in reach.
  const WINDOW = 48;
  // A trailing shortcut hint such as "(y)", "(esc)" or "(shift+tab)".
  const HINT = /\s*\((?:[a-z]|esc|enter|tab|shift\+tab|ctrl\+[a-z])\)\s*$/i;
  const DIFF_START = /^(?:@@ |diff --git |--- a\/|\+\+\+ b\/)/;
  const DIFF_BODY = /^[ +\-@\\]/;
  const NUMBERED_DIFF = /^\s*\d+\s([+-])(?:\s|$)/;
  const ERROR = /(?:\b(?:error|errors|failed|failure|fatal|panic|panicked|exception|traceback|denied)\b|[✗✘])/i;
  const NOT_ERROR = /\b(?:0|no|zero) (?:errors?|failures?|failed)\b/i;
  const WARNING = /\bwarn(?:ing|ings)?\b/i;
  const SUCCESS = /(?:[✓✔]|\b(?:passed|succeeded|success)\b)/i;
  const AGENT_STEP = /^\s*[⏺●•]\s/;
  const AGENT_DETAIL = /^\s*⎿/;
  const PROMPT = /^\s*(?:[$%❯›]|>)\s/;

  /** One highlight kind per line: add, del, err, warn, ok, step, dim, prompt, or "". */
  function lineKinds(lines) {
    let inDiff = false;
    return lines.map((line) => {
      if (DIFF_START.test(line)) {
        inDiff = true;
        return "dim";
      }
      if (inDiff && !DIFF_BODY.test(line)) inDiff = false;
      if (inDiff && line[0] === "+") return "add";
      if (inDiff && line[0] === "-") return "del";
      const numbered = NUMBERED_DIFF.exec(line);
      if (numbered) return numbered[1] === "+" ? "add" : "del";
      if (ERROR.test(line) && !NOT_ERROR.test(line)) return "err";
      if (WARNING.test(line)) return "warn";
      if (SUCCESS.test(line)) return "ok";
      if (AGENT_STEP.test(line)) return "step";
      if (AGENT_DETAIL.test(line)) return "dim";
      if (PROMPT.test(line)) return "prompt";
      return "";
    });
  }

  function cleanLabel(raw) {
    return raw.replace(PREVIEW_GAP, "").replace(HINT, "").replace(/\s+/g, " ").trim().slice(0, 64);
  }

  /**
   * The menu an agent is asking from, near the bottom of the screen: options numbered from 1, one
   * of them marked as selected. Null when there is none, so ordinary numbered output never shows
   * buttons. Each option carries its description, its checkbox in a multi-select question, and
   * whether it is the free-text row. Claude's unnumbered Next and Chat rows count as options, so
   * arrow steps match what the agent sees.
   */
  function choices(text) {
    const lines = String(text).split("\n").map((line) => line.replace(BOX_EDGE, ""));
    let end = lines.length - 1;
    while (end >= 0 && !lines[end].trim()) end -= 1;
    return numberedChoices(lines, end) ?? plainChoices(lines, end);
  }

  function numberedChoices(lines, end) {
    let options = [];
    let numbered = 0;
    let selected = -1;
    let lastLine = -1;
    let detailCol = -1;
    for (let i = Math.max(0, end - WINDOW); i <= end; i += 1) {
      const line = lines[i];
      const option = OPTION.exec(line);
      if (option) {
        const number = Number(option[3]);
        if (number === 1) {
          options = [];
          numbered = 0;
          selected = -1;
        } else if (number !== numbered + 1) {
          detailCol = -1;
          continue;
        }
        numbered = number;
        const label = cleanLabel(option[5]);
        options.push({
          label,
          detail: "",
          number,
          checked: option[4] === undefined ? null : option[4] !== " ",
          typed: TYPED.test(label),
        });
        if (option[2]) selected = options.length - 1;
        lastLine = i;
        detailCol = option[1].length;
        continue;
      }
      const action = numbered > 0 ? ACTION.exec(line) : null;
      if (action) {
        options.push({ label: action[3], detail: "", number: null, checked: null, typed: false });
        if (action[2]) selected = options.length - 1;
        lastLine = i;
        detailCol = -1;
        continue;
      }
      const last = options[options.length - 1];
      const indent = line.length - line.trimStart().length;
      if (last && detailCol > 0 && indent === detailCol && line.trim() && !PREVIEW_LINE.test(line.trim())) {
        last.detail = cleanDetail(`${last.detail} ${line}`);
      } else {
        detailCol = -1;
      }
    }
    if (numbered < 2 || selected < 0 || end - lastLine > 8) return null;
    // A pointer on an unnumbered row counts only under the menu's own key hint.
    if (options[selected].number === null && !MENU_HINT.test(lines.slice(lastLine + 1, end + 1).join("\n"))) {
      return null;
    }
    return { options, selected };
  }

  /**
   * A menu without numbers, such as Claude's folder trust question: the pointer row and the rows
   * aligned with its label, directly above the menu's key hint. The hint is required, so a prompt
   * line that starts with the same pointer is never read as a menu.
   */
  function plainChoices(lines, end) {
    let hint = -1;
    for (let i = end; i >= Math.max(0, end - 6); i -= 1) {
      if (MENU_HINT.test(lines[i])) hint = i;
    }
    if (hint < 0) return null;
    let last = hint - 1;
    while (last >= 0 && !lines[last].trim()) last -= 1;
    let first = last;
    let pointer = -1;
    let column = -1;
    for (let i = last; i >= Math.max(0, last - MAX_PLAIN); i -= 1) {
      const line = lines[i];
      const marked = PLAIN_POINTER.exec(line);
      const indent = line.length - line.trimStart().length;
      if (marked && pointer < 0) {
        pointer = i;
        column = marked[1].length;
      } else if (!line.trim() || marked || OPTION.exec(line)) {
        break;
      } else if (column >= 0 && indent !== column) {
        break;
      }
      first = i;
    }
    if (pointer < 0) return null;
    const rows = [];
    for (let i = first; i <= last; i += 1) {
      const line = lines[i];
      if (i !== pointer && line.length - line.trimStart().length !== column) return null;
      rows.push({ line: i, label: cleanLabel(i === pointer ? line.slice(column) : line) });
    }
    if (rows.length < 2 || rows.length > MAX_PLAIN || rows.some((row) => !row.label)) return null;
    return {
      options: rows.map((row, index) => ({ label: row.label, detail: "", number: index + 1, checked: null, typed: false })),
      selected: rows.findIndex((row) => row.line === pointer),
    };
  }

  const QUESTION_LINES = 4;
  const QUESTION_MAX = 240;

  /**
   * The question above a numbered menu: the text lines just over option 1, up to the blank line
   * before them. Empty when there is no such menu or nothing stands above it.
   */
  function question(text) {
    const lines = String(text).split("\n").map((line) => line.replace(BOX_EDGE, ""));
    let end = lines.length - 1;
    while (end >= 0 && !lines[end].trim()) end -= 1;
    let first = -1;
    for (let i = end; i >= Math.max(0, end - WINDOW); i -= 1) {
      const option = OPTION.exec(lines[i]);
      if (option && Number(option[3]) === 1) {
        first = i;
        break;
      }
    }
    if (first < 0) return "";
    const taken = [];
    let i = first - 1;
    while (i >= 0 && !lines[i].trim()) i -= 1;
    for (; i >= 0 && taken.length < QUESTION_LINES; i -= 1) {
      const line = lines[i].trim();
      if (!line || isRule(line)) break;
      taken.unshift(line);
    }
    const joined = taken.join(" ").replace(/\s+/g, " ").trim();
    return joined.length > QUESTION_MAX ? `${joined.slice(0, QUESTION_MAX - 1)}\u2026` : joined;
  }

  function cleanDetail(raw) {
    const text = raw.replace(/\s+/g, " ").trim();
    return text.length > 140 ? `${text.slice(0, 139)}\u2026` : text;
  }

  /** Arrow keys that move the selection from `from` to `to`, then Enter unless `enter` is false. */
  function keysFor(from, to, enter = true) {
    const step = to > from ? "down" : "up";
    const keys = Array(Math.abs(to - from)).fill(step);
    return enter ? [...keys, "enter"] : keys;
  }

  // Wrapping. The lead of a line (indent, box edge, bullet or number) hangs, so a wrapped line
  // continues under its own text. Group 1 is the lead.
  const LEAD = /^(\s*(?:[│┃|]\s+)?(?:(?:[⏺●•◦▪▸‣⎿✻*+\-❯›>]|\d{1,3}[.)])\s+)?)(?=\S)/;
  const MAX_LEAD = 16;
  const RULE = /[─━═┄┅┈┉╌╍⎯▔▁_-]/g;
  const BOX_START = /^\s*[│┃]/;
  const BOX_END = /\s+[│┃]\s*$/;
  const NO_JOIN = new Set(["add", "del"]);

  function leadOf(text) {
    const found = LEAD.exec(text);
    return found && found[1].length <= MAX_LEAD ? found[1] : "";
  }

  function isRule(line) {
    const marks = line.match(RULE);
    if (!marks || marks.length < 8) return false;
    return marks.length >= 0.6 * line.replace(/\s/g, "").length;
  }

  /**
   * Rows for the wrapped view. `lead + body + tail` is the line; `tail` is a box's padding and
   * right edge, which a narrow screen drops. A line an agent broke because it reached the
   * terminal's width is joined with its continuation (same hanging column, no marker of its own),
   * so the phone wraps the sentence once instead of leaving a short fragment after every line.
   * `src` says where each part comes from, as `[line, start, end]` (a body joined from several
   * lines lists each piece, with " " between them), so colours can follow the text.
   */
  function wrapRows(lines, kinds, cols) {
    const rows = [];
    const reach = cols > 0 ? Math.max(40, cols - 24) : Infinity;
    let open = null;
    lines.forEach((line, index) => {
      const kind = (kinds && kinds[index]) || "";
      if (isRule(line)) {
        rows.push({ lead: "", body: line, tail: "", rule: true, kind, src: { lead: null, body: [[index, 0, line.length]], tail: null } });
        open = null;
        return;
      }
      let text = line;
      let tail = "";
      const edge = BOX_START.test(line) ? BOX_END.exec(line) : null;
      if (edge && edge.index > 0) {
        tail = edge[0];
        text = line.slice(0, edge.index);
      }
      const lead = leadOf(text);
      const body = text.slice(lead.length);
      const width = text.trimEnd().length;
      if (
        open &&
        body &&
        lead === open.hang &&
        Boolean(tail) === open.boxed &&
        open.width >= reach &&
        !NO_JOIN.has(kind) &&
        (kind === "" || kind === open.row.kind)
      ) {
        const trimmed = open.row.body.trimEnd();
        const pieces = open.row.src.body;
        const last = pieces[pieces.length - 1];
        if (Array.isArray(last)) last[2] -= open.row.body.length - trimmed.length;
        pieces.push(" ", [index, lead.length, text.length]);
        open.row.body = `${trimmed} ${body}`;
        open.width = width;
        return;
      }
      const row = {
        lead,
        body,
        tail,
        rule: false,
        kind,
        src: {
          lead: lead ? [index, 0, lead.length] : null,
          body: [[index, lead.length, text.length]],
          tail: tail ? [index, text.length, line.length] : null,
        },
      };
      rows.push(row);
      open = body && !NO_JOIN.has(kind) ? { row, hang: lead.replace(/[^\s│┃|]/g, " "), boxed: Boolean(tail), width } : null;
    });
    return rows;
  }

  /**
   * The styled pieces of `text.slice(start, end)`: `runs` are flat `[length, style]` pairs over the
   * whole line (style -1 is the terminal's default). Returns `[text, style]` pairs; text past the
   * runs keeps the default.
   */
  function slices(text, runs, start, end) {
    const out = [];
    let at = 0;
    for (let i = 0; runs && i < runs.length && at < end; i += 2) {
      const next = at + runs[i];
      const from = Math.max(at, start);
      const to = Math.min(next, end);
      if (to > from) out.push([text.slice(from, to), runs[i + 1]]);
      at = next;
    }
    const covered = Math.max(start, Math.min(at, end));
    if (covered < end) out.push([text.slice(covered, end), -1]);
    return out;
  }

  const MAX_PANES = 16;
  const EDGE = 0.002;

  /** A pane's [x, y, width, height] as fractions of its tab, or null when it is not one. */
  function paneBox(value) {
    if (!Array.isArray(value) || value.length !== 4) return null;
    if (!value.every((n) => typeof n === "number" && Number.isFinite(n))) return null;
    const [x, y, w, h] = value;
    if (x < 0 || y < 0 || w <= 0 || h <= 0 || x + w > 1 + EDGE || y + h > 1 + EDGE) return null;
    return [x, y, w, h];
  }

  /** Boxes that tile one tab: no overlaps, and together about the whole of it. */
  function tiles(boxes) {
    let area = 0;
    for (let i = 0; i < boxes.length; i++) {
      const [x, y, w, h] = boxes[i];
      area += w * h;
      for (let j = 0; j < i; j++) {
        const [ox, oy, ow, oh] = boxes[j];
        const across = Math.min(x + w, ox + ow) - Math.max(x, ox);
        const down = Math.min(y + h, oy + oh) - Math.max(y, oy);
        if (across > EDGE && down > EDGE) return false;
      }
    }
    return Math.abs(area - 1) < 0.02;
  }

  /**
   * The terminal list as rows: the panes of one split tab, listed next to each other, become a
   * group with the tab's title and every pane's box. Anything malformed stays plain rows.
   */
  function paneGroups(terminals) {
    const out = [];
    const list = Array.isArray(terminals) ? terminals : [];
    let at = 0;
    while (at < list.length) {
      const first = list[at];
      let end = at + 1;
      if (first && first.pane !== undefined && Number.isSafeInteger(first.tab)) {
        while (end < list.length && list[end] && list[end].tab === first.tab) end++;
      }
      const run = list.slice(at, end);
      const boxes = run.map((terminal) => paneBox(terminal && terminal.pane));
      const grouped =
        run.length >= 2 &&
        run.length <= MAX_PANES &&
        typeof first.tabTitle === "string" &&
        boxes.every(Boolean) &&
        tiles(boxes);
      if (grouped) {
        out.push({ group: true, tab: first.tab, title: first.tabTitle, terminals: run, boxes });
      } else {
        for (const terminal of run) out.push({ group: false, terminal });
      }
      at = end;
    }
    return out;
  }

  /**
   * Pane rectangles for a layout icon `size` units square, `gap` units apart where panes meet and
   * flush with the icon's edge elsewhere. Every rectangle keeps at least one unit each way.
   */
  function paneIcon(boxes, size, gap) {
    const half = gap / 2;
    const at = (value) => Math.round(value * 100) / 100;
    return boxes.map(([x, y, w, h]) => {
      const left = x * size + (x > EDGE ? half : 0);
      const top = y * size + (y > EDGE ? half : 0);
      const right = (x + w) * size - (x + w < 1 - EDGE ? half : 0);
      const bottom = (y + h) * size - (y + h < 1 - EDGE ? half : 0);
      return { x: at(left), y: at(top), w: at(Math.max(right - left, 1)), h: at(Math.max(bottom - top, 1)) };
    });
  }

  root.TeraxScreen = { lineKinds, choices, question, keysFor, wrapRows, slices, paneGroups, paneIcon };
})(globalThis);
