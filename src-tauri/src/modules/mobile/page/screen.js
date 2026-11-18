"use strict";
// Pure helpers for the terminal view: light highlighting and the answer choices of an agent's
// question. No DOM, so they run the same in tests.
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

  root.TeraxScreen = { lineKinds, choices, keysFor };
})(globalThis);
