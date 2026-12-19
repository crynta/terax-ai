"use strict";
// Pure helpers for the page: light highlighting, the answer choices of an agent's question and
// answering them, the split panes of the terminal list, and the ordering rules for replies and
// pairing. No DOM, so they run the same in tests.
(function (root) {
  const BOX_EDGE = /^\s*[│┃|]\s?|\s?[│┃|]\s*$/g;
  // A menu line: an optional pointer, a number, a multi-select checkbox, then the label.
  // "❯ 1. Yes", "  2) No", "  3. [✔] Linux". Group 1 runs up to where the label starts.
  const OPTION = /^(\s*(?:([❯›>▸▶➤])\s*)?(\d{1,2})[.)]\s+(?:\[([ ✔✓xX])\]\s+)?)(\S.*?)\s*$/;
  // Claude's question menus also have unnumbered rows the pointer can rest on.
  const ACTION = /^(\s*(?:([❯›>▸▶➤])\s*)?)(Next|Submit|Chat about this)\s*$/;
  // Claude names its free-text row "Type something." in a single choice and "Type something else" beside ticks.
  const TYPED = /^type something(?: else)?\.?$/i;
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
    return { options, selected, numbered: true };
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
      // The numbers are ours: the menu shows none, so its digits press nothing.
      numbered: false,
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

  // Answering an agent's menu. The pointer moves while an answer's keys arrive, so a menu is known
  // by its question, labels and ticks, never by where the pointer is.
  function menuKey(asked, found) {
    return [asked || "", ...found.options.map((option) => `${option.checked ? "x" : "-"}${option.label}`)].join("\n");
  }

  // How long, and through how many later request ids of this tab, the page may reuse an id for a
  // retry. Terax remembers an id for 24 hours and through the next 1023 ids of the phone
  // (mobile/dedupe.rs); these stay inside both, leaving room for another open tab of the phone.
  const RETRY_ID_MAX_AGE_MS = 23 * 60 * 60 * 1000;
  const RETRY_ID_MAX_LATER = 512;
  // Past this a key that got no answer has settled one way or the other on the Mac (Terax waits
  // 5 s for the window, then a minute more for a late answer), so the live screen is the truth.
  const ANSWER_SETTLE_MS = 90 * 1000;

  /**
   * Whether a request id taken at `held.at`, as this tab's `held.seq`th fresh id, may still be
   * reused: Terax is sure to remember it, so a retry runs at most once.
   */
  function retryIdUsable(held, now, idsSent) {
    if (!held || !Number.isFinite(held.at) || !Number.isSafeInteger(held.seq)) return false;
    return now - held.at < RETRY_ID_MAX_AGE_MS && idsSent - held.seq < RETRY_ID_MAX_LATER;
  }

  /**
   * What the page offers for a terminal's menu, given the answer held for it: "open" for a new
   * answer, "blocked" while an answer's keys go out or just went out, "retry" when an answer
   * failed and can be sent again under its own request ids, "unconfirmed" when it failed and
   * cannot, so only the live screen can say whether it ran.
   */
  function menuState(guard, key, now, retryMs, idsSent) {
    if (!guard) return "open";
    if (guard.sending) return "blocked";
    if (guard.failed) {
      if (guard.key !== key) return "blocked";
      return !guard.unconfirmed && retryIdUsable(guard, now, idsSent) ? "retry" : "unconfirmed";
    }
    return guard.key === key && now - guard.sentAt < retryMs ? "blocked" : "open";
  }

  /** Whether a terminal's menu must not get a new answer now; see `menuState`. */
  function menuBlocked(guard, key, now, retryMs, idsSent = 0) {
    return menuState(guard, key, now, retryMs, idsSent) !== "open";
  }

  /**
   * Sends one answer's keys in order, guarded per terminal in `guards` so two answers never
   * interleave. Each key has its own request id, kept with the answer: a failed answer stays
   * held, and answering that same menu again resends the same keys under the same ids from the
   * first one not confirmed, so Terax never runs a key twice. "blocked" sends nothing, "failed"
   * stopped at a key that did not go out.
   */
  async function answerMenu(guards, leaf, key, keys, io) {
    let guard = guards.get(leaf);
    const now = io.now();
    const offer = menuState(guard, key, now, io.retryMs, io.idsSent());
    // A Retry names the answer it resends; one released or replaced since does nothing.
    if (io.retryOf !== undefined && (io.retryOf !== guard || offer !== "retry")) return "blocked";
    if (offer === "retry") {
      guard.failed = false;
      guard.sending = true;
    } else if (offer === "open" && keys.length > 0) {
      const seq = io.idsSent() + 1;
      guard = {
        key,
        keys: [...keys],
        rids: keys.map(() => io.newId()),
        done: 0,
        sending: true,
        failed: false,
        unconfirmed: false,
        sentAt: 0,
        at: now,
        seq,
      };
      guards.set(leaf, guard);
    } else {
      return "blocked";
    }
    while (guard.done < guard.keys.length) {
      let outcome;
      try {
        outcome = await io.send(guard.keys[guard.done], guard.rids[guard.done]);
      } catch {
        outcome = false;
      }
      const ok = outcome === true || (outcome && outcome.ok === true);
      if (!ok) {
        guard.sending = false;
        guard.failed = true;
        // Terax could not tell whether this key ran; its id is refused from now on.
        if (outcome && outcome.code === "unconfirmed") guard.unconfirmed = true;
        return "failed";
      }
      guard.done += 1;
    }
    guard.sending = false;
    guard.sentAt = io.now();
    // Arrows without Enter only move the pointer (to the free-text row): nothing was answered, so
    // the menu stays open for the text typed next. Enter or an option's digit answers it.
    const last = guard.keys[guard.keys.length - 1];
    if (last !== "enter" && !/^[1-9]$/.test(last) && guards.get(leaf) === guard) guards.delete(leaf);
    return "sent";
  }

  /**
   * Gives up a failed answer instead of retrying it. Its keys may still have reached the terminal,
   * so it is held as unconfirmed: the menu comes back only once a live screen shows it changed,
   * or after its keys have surely settled. False when that answer is no longer held.
   */
  function discardAnswer(guards, leaf, guard) {
    if (!guard || guards.get(leaf) !== guard || !guard.failed) return false;
    guard.unconfirmed = true;
    guard.discarded = true;
    return true;
  }

  /**
   * Whether the live screen frees a terminal's held answer: its keys are not going out and the
   * screen shows no menu, or another one, so the same question asked again shows at once. A
   * failed answer that can no longer be retried is freed by any live screen once its keys have
   * surely settled on the Mac, so a new answer starts from where the pointer really is.
   */
  function guardReleased(guard, liveKey, now = 0, idsSent = 0) {
    if (!guard || guard.sending) return false;
    if (liveKey !== guard.key) return true;
    return (
      guard.failed === true &&
      (guard.unconfirmed || !retryIdUsable(guard, now, idsSent)) &&
      now - guard.at >= ANSWER_SETTLE_MS
    );
  }

  /**
   * What the page offers for a send it could not confirm: "retry" under its own request id while
   * Terax is sure to remember it, else "resend", a new deliberate send with a new id. A send Terax
   * itself refused as unconfirmed may have run; sending it again is only ever a new send.
   */
  function unsentOffer(unsent, now, idsSent) {
    if (!unsent || typeof unsent.rid !== "string") return "resend";
    if (unsent.code === "unconfirmed") return "resend";
    return retryIdUsable(unsent, now, idsSent) ? "retry" : "resend";
  }

  /**
   * Edit turns an unsent text into a new send. One that may have arrived ("retry": Terax did not
   * confirm it) is first marked `warned` and shown as such; only a second tap edits it.
   */
  function unsentEdit(unsent, now, idsSent) {
    if (unsent.warned || unsentOffer(unsent, now, idsSent) !== "retry") return "edit";
    unsent.warned = true;
    return "warn";
  }

  /** Whether an alert banner can be seen: shown, its layer not hidden, and no sheet over it. */
  function alertOnScreen(showing, layerHidden, covered) {
    return showing === true && !layerHidden && !covered;
  }

  /** The notifications switch as stored, which another tab of the page may have changed. */
  function storedNotify(raw) {
    try {
      return JSON.parse(raw || "{}")?.notify === true;
    } catch {
      return false;
    }
  }

  // A held answer's live screen is asked again after 30 s, doubling to at most 5 minutes.
  const RECHECK_FIRST_MS = 30000;
  const RECHECK_MAX_MS = 300000;

  function recheckDelay(tries) {
    const step = Number.isSafeInteger(tries) && tries > 0 ? Math.min(tries, 10) : 0;
    return Math.min(RECHECK_FIRST_MS * 2 ** step, RECHECK_MAX_MS);
  }

  /** Whether to hand Terax the push subscription again: alerts on, none in flight, not too often. */
  function renewDue(notify, pending, last, now, gap) {
    return notify === true && !pending && now - last >= gap;
  }

  /** Unsent texts of terminals that are still listed; the others can never be sent. */
  function liveUnsent(unsent, leaves) {
    const known = new Set(leaves);
    return unsent.filter((item) => known.has(item.leaf));
  }

  /**
   * Hands this browser's push subscription to Terax. Terax answers `gone` when it is the one its
   * push service said no longer exists; then the page drops it and hands over a new one, once.
   */
  async function handOverSubscription(io) {
    let subscription = await io.current();
    if ((await io.send(subscription))?.gone !== true) return subscription;
    await io.drop(subscription);
    subscription = await io.fresh();
    if ((await io.send(subscription))?.gone === true) {
      throw new Error("This browser keeps a push subscription its push service dropped. Turn notifications off and on again.");
    }
    return subscription;
  }

  /** The key of the menu a screen shows, or null when it shows none. */
  function menuKeyOf(text) {
    const found = text ? choices(text) : null;
    return found ? menuKey(question(text), found) : null;
  }

  /** The next session handshake counter: above the last one, and the clock when that is higher. */
  function nextHandshakeCounter(last, now) {
    const base = Number.isSafeInteger(last) && last > 0 ? last : 0;
    return Math.max(base + 1, Number.isSafeInteger(now) ? now : 0);
  }

  // Alerts carried in replies: at most this many shown at once, ids remembered to skip repeats.
  const MAX_ALERTS_SHOWN = 3;
  const MAX_ALERT_IDS = 64;
  // How long a proof rides on requests; Terax needs it within a few seconds.
  const PROOF_KEEP_MS = 30000;
  const MAX_PROOFS = 16;

  /**
   * Alerts Terax offers this page in its replies while it waits to hear whether the page showed
   * them. Each is taken once (Terax repeats it on every reply until its grace ends), kept until
   * dismissed or opened, newest first, and only well formed ones are kept.
   */
  function alertInbox() {
    const known = [];
    let shown = [];
    return {
      /** The alerts in `list` not seen before; they join the shown ones. */
      take(list) {
        if (!Array.isArray(list)) return [];
        const fresh = [];
        for (const item of list.slice(0, 16)) {
          if (!item || !Number.isSafeInteger(item.id) || item.id <= 0 || known.includes(item.id)) continue;
          if (typeof item.title !== "string" || !Number.isSafeInteger(item.leaf) || item.leaf < 0) continue;
          known.push(item.id);
          if (known.length > MAX_ALERT_IDS) known.shift();
          fresh.push({
            id: item.id,
            kind: typeof item.kind === "string" ? item.kind : "",
            title: item.title,
            body: typeof item.body === "string" ? item.body : "",
            leaf: item.leaf,
            agent: typeof item.agent === "string" ? item.agent : null,
          });
        }
        shown = [...[...fresh].reverse(), ...shown].slice(0, MAX_ALERTS_SHOWN);
        return fresh;
      },
      dismiss(id) {
        shown = shown.filter((alert) => alert.id !== id);
      },
      shown() {
        return shown;
      },
      showing(id) {
        return shown.some((alert) => alert.id === id);
      },
    };
  }

  /**
   * When this page may tell Terax it showed an alert: only for that alert's id, once it was on
   * screen while the page was visible and still is a moment later (after `settle`). A hidden page,
   * or one hidden or reconnected meanwhile, proves nothing. Terax pushes to a phone that cannot
   * prove it, so a wrong "no" costs a duplicate notification and only a wrong "yes" could lose one.
   */
  function alertProof() {
    let generation = 0;
    let proved = [];
    let pending = new Set();
    return {
      /**
       * An alert is on screen (see `alertOnScreen`): a ticket to settle after the dwell, or null
       * when it is proved already or a ticket for it is still running.
       */
      shown(id, visible) {
        if (!visible || !Number.isSafeInteger(id) || pending.has(id) || proved.some((item) => item.id === id)) return null;
        pending.add(id);
        return { id, generation };
      },
      /** True when the alert stayed on screen with the page visible: send the proof now. */
      settle(ticket, visible, onScreen, now) {
        if (!ticket) return false;
        if (ticket.generation === generation) pending.delete(ticket.id);
        if (!visible || !onScreen || ticket.generation !== generation) return false;
        proved = [...proved.filter((item) => item.id !== ticket.id), { id: ticket.id, at: now }].slice(-MAX_PROOFS);
        return true;
      },
      /** The page was hidden or something covered the alerts: running tickets prove nothing. */
      hidden() {
        generation += 1;
        pending = new Set();
      },
      /** A new session: Terax heard nothing from this one yet, and earlier tickets prove nothing. */
      reset() {
        generation += 1;
        pending = new Set();
        proved = [];
      },
      /** The ids to send as `pa` with a request, or null. */
      echo(visible, now) {
        if (!visible) return null;
        proved = proved.filter((item) => now - item.at < PROOF_KEEP_MS);
        return proved.length > 0 ? proved.map((item) => item.id) : null;
      },
    };
  }

  /**
   * Orders MenuTools replies. A status asked while an action was on its way, or before it ended,
   * may predate it, and an older status must not replace a newer one.
   */
  function macReplies() {
    let started = 0;
    let applied = 0;
    let barrier = 0;
    let actions = 0;
    return {
      begin(kind) {
        started += 1;
        if (kind === "action") actions += 1;
        return { seq: started, kind };
      },
      /** Whether the reply of `ticket` may be applied; call once per ticket, also on failure. */
      settle(ticket, ok) {
        if (ticket.kind === "action") {
          actions -= 1;
          barrier = started;
          if (ok) applied = Math.max(applied, ticket.seq);
          return ok;
        }
        if (!ok || actions > 0 || ticket.seq <= barrier || ticket.seq <= applied) return false;
        applied = ticket.seq;
        return true;
      },
    };
  }

  /**
   * Stable keys for MenuTools sessions, which carry no id: agent, app, project and name, with a
   * count for rows that share all four, so a reordered list keeps each key on its session.
   */
  function sessionKeys(sessions) {
    const seen = new Map();
    return sessions.map((session) => {
      const field = (name) => (session && typeof session[name] === "string" ? session[name] : "");
      const base = JSON.stringify(["agent", "app", "project", "name"].map(field));
      const count = seen.get(base) ?? 0;
      seen.set(base, count + 1);
      return `m${base}#${count}`;
    });
  }

  const SESSION_LIST = 12;
  const SESSION_TEXT = 160;

  /**
   * The subagents and shells MenuTools reports for a session outside Terax, in the shape the
   * page's cards read for Terax's own agents; null when it reports none. Malformed entries are
   * dropped and every list and text is capped again, since the reply crossed a process boundary.
   */
  function sessionTasks(session) {
    if (!session || typeof session !== "object") return null;
    const text = (value) => (typeof value === "string" ? value.trim().slice(0, SESSION_TEXT) : "");
    const count = (value) => (Number.isInteger(value) && value > 0 ? value : 0);
    const subagentList = (Array.isArray(session.subagents) ? session.subagents : [])
      .filter((item) => item && typeof item === "object" && (text(item.description) || text(item.type)))
      .slice(0, SESSION_LIST)
      .map((item) => ({
        description: text(item.description) || text(item.type),
        type: text(item.type),
        model: text(item.model),
        activity: text(item.activity),
      }));
    const shellList = (Array.isArray(session.shells) ? session.shells : [])
      .filter((item) => item && typeof item === "object" && text(item.command))
      .slice(0, SESSION_LIST)
      .map((item) => {
        const ports = (Array.isArray(item.ports) ? item.ports : [])
          .filter((port) => Number.isInteger(port) && port > 0 && port < 65536)
          .slice(0, 4);
        const program = text(item.program);
        const where = ports.map((port) => `:${port}`).join(" ");
        const kind = item.server === true ? "Server" : program;
        return { description: [kind, where].filter(Boolean).join(" · "), command: text(item.command), server: item.server === true };
      });
    const subagents = Math.max(count(session.subagentCount), subagentList.length);
    const shells = Math.max(count(session.shellCount), shellList.length);
    if (!subagents && !shells) return null;
    return {
      subagents,
      subagentNames: subagentList.map((item) => item.description),
      subagentList,
      shells,
      shellList,
    };
  }

  /**
   * What a page opened with a pairing code does. "pair" when there is no saved device or Terax
   * refused it; "drop" the code when the saved device opened a session, so a scan does not take
   * another of the four slots; "keep" it for a reload when Terax could not be reached.
   */
  function pairingPlan(hasCode, hasDevice, session) {
    if (!hasCode) return "none";
    if (!hasDevice || session === "unpaired") return "pair";
    return session === "open" ? "drop" : "keep";
  }

  /**
   * The keys that answer option `index`. "numbers" presses the option's own digit, as the agent's
   * menu takes it, when the menu shows real numbers 1 to 9 and the answer is one pick; a
   * multi-select, the free-text row, an unnumbered row or a menu without numbers (whose numbers
   * are ours) falls back to arrows and Enter, as "cards" always does.
   */
  // Agents whose menus take an option's number as the answer: one key straight to it, whatever
  // the pointer shows, where arrows counted from a screen a moment old could land one off.
  const DIGIT_AGENTS = ["claude"];

  function answerKeys(found, index, agent) {
    const option = found?.options?.[index];
    if (!option) return [];
    const multi = found.options.some((item) => item.checked !== null);
    if (
      DIGIT_AGENTS.includes(agent) &&
      found.numbered === true &&
      !multi &&
      !option.typed &&
      Number.isInteger(option.number) &&
      option.number >= 1 &&
      option.number <= 9
    ) {
      return [String(option.number)];
    }
    return keysFor(found.selected, index, !option.typed);
  }

  // Fit to phone width: box borders, rules and the padding that lines text up at the Mac's width
  // only make sense there. Each kept line remembers the screen line it came from.
  const SIDE_BORDER = /^(\s*)[│┃║]\s?(.*?)\s*[│┃║]$/;
  const LEFT_BAR = /^(\s*)[▌▎┃]\s?/;
  const RULE_ONLY = /^[\s─━═╌╍┄┅┈┉╭╮╰╯┌┐└┘├┤┬┴┼╔╗╚╝]+$/;
  const INNER_GAP = /(\S) {4,}(?=\S)/g;
  const SHORT_RULE = 16;

  function stripBorders(line) {
    const boxed = SIDE_BORDER.exec(line);
    if (boxed) return `${boxed[1]}${boxed[2]}`;
    return line.replace(LEFT_BAR, "$1");
  }

  /** `[{ text, line }]`: the screen's lines without borders, wide gaps or repeated blank lines. */
  function reflowLines(lines) {
    const out = [];
    let blanks = 0;
    lines.forEach((raw, index) => {
      const line = stripBorders(String(raw).trimEnd()).trimEnd();
      if (line === "") {
        blanks += 1;
        if (blanks === 1) out.push({ text: "", line: index });
        return;
      }
      blanks = 0;
      if (RULE_ONLY.test(line)) {
        out.push({ text: line.length > SHORT_RULE ? "\u2500".repeat(SHORT_RULE) : line.trim(), line: index });
        return;
      }
      out.push({ text: line.replace(INNER_GAP, "$1  "), line: index });
    });
    return out;
  }

  function reflowForPhone(text) {
    return reflowLines(String(text).split("\n"))
      .map((row) => row.text)
      .join("\n");
  }

  // Live typing: the text box is mirrored into the terminal as it changes. Deletions are DEL bytes,
  // one per code point, as a line editor's Backspace removes one character.
  const DEL = "\x7f";
  const LIVE_CHUNK = 4000;

  /** What turns terminal text `from` into `to`: DELs back to the shared start, then the rest. */
  function typedDelta(from, to) {
    const a = Array.from(String(from));
    const b = Array.from(String(to));
    let same = 0;
    while (same < a.length && same < b.length && a[same] === b[same]) same += 1;
    return DEL.repeat(a.length - same) + b.slice(same).join("");
  }

  /** `text` in pieces of at most `max` UTF-16 units, never splitting a surrogate pair. */
  function textChunks(text, max = LIVE_CHUNK) {
    const out = [];
    let piece = "";
    for (const point of String(text)) {
      if (piece.length + point.length > max && piece) {
        out.push(piece);
        piece = "";
      }
      piece += point;
    }
    if (piece) out.push(piece);
    return out;
  }

  function sentOk(outcome) {
    return outcome === true || (outcome != null && outcome.ok === true);
  }

  /**
   * One terminal's live typing. `input(value)` follows the text box; `press(key)` ends the text
   * typed so far with a key (Enter, an arrow) and starts afresh; `paste(value)` does the same with
   * a paste for a box that now holds line breaks, which must never be typed as Enter. Requests go out one at a time in
   * order, each with a new request id; text typed while one is out is sent as one delta when it
   * returns. A request that fails stops everything: the terminal may hold any part of it, so
   * nothing more is sent from a guess, and `io.failed` hears what was not confirmed.
   * io: `send(method, params, rid)` (true, or `{ ok }`), `newId()`, `failed({ text, keys })`.
   */
  function liveTyper(io) {
    // In order: the text a segment leaves in the terminal, then the key (or `{ paste }`) that ends
    // it. The last one is open: it follows the box and has no key yet.
    const segments = [{ want: "", key: null, waiters: [] }];
    let sent = "";
    let busy = false;
    let dead = false;
    let frozen = false;

    function settle(segment, ok) {
      for (const resolve of segment.waiters) resolve(ok);
      segment.waiters = [];
    }

    function fail() {
      dead = true;
      const head = segments[0];
      const pasted = (segment) => (segment.key !== null && typeof segment.key === "object" ? segment.key.paste : "");
      const text = [
        head && head.want !== sent ? head.want : "",
        head ? pasted(head) : "",
        ...segments.slice(1).flatMap((segment) => [segment.want, pasted(segment)]),
      ]
        .filter(Boolean)
        .join(" ");
      const keys = segments.filter((segment) => typeof segment.key === "string").map((segment) => segment.key);
      for (const segment of segments) settle(segment, false);
      segments.length = 0;
      io.failed({ text, keys });
    }

    async function attempt(method, params) {
      try {
        return sentOk(await io.send(method, params, io.newId()));
      } catch {
        return false;
      }
    }

    async function pump() {
      if (busy) return;
      busy = true;
      try {
        while (!dead && segments.length > 0) {
          const head = segments[0];
          if (sent !== head.want) {
            const target = head.want;
            for (const piece of textChunks(typedDelta(sent, target))) {
              if (!(await attempt("send", { text: piece, enter: false }))) {
                fail();
                return;
              }
            }
            sent = target;
            continue;
          }
          if (head.key === null) break;
          const ended =
            typeof head.key === "string"
              ? await attempt("key", { key: head.key })
              : await attempt("send", { text: head.key.paste, enter: false });
          if (!ended) {
            fail();
            return;
          }
          segments.shift();
          sent = "";
          settle(head, true);
        }
      } finally {
        busy = false;
      }
    }

    return {
      input(value) {
        if (dead || frozen) return;
        segments[segments.length - 1].want = String(value);
        void pump();
      },
      /** Resolves true once the key went out, false when it did not. */
      press(key) {
        if (dead || frozen) return Promise.resolve(false);
        const open = segments[segments.length - 1];
        open.key = key;
        segments.push({ want: "", key: null, waiters: [] });
        const done = new Promise((resolve) => open.waiters.push(resolve));
        void pump();
        return done;
      },
      /**
       * The box now holds `value`, with line breaks. What it shares with what was typed stays,
       * the rest goes as one paste without Enter (Terax pastes text that has a line break), and
       * the box starts afresh. Resolves true once the paste went out.
       */
      paste(value) {
        if (dead || frozen) return Promise.resolve(false);
        const open = segments[segments.length - 1];
        const before = Array.from(open.want);
        const after = Array.from(String(value).replace(/\r\n?/g, "\n"));
        let same = 0;
        while (same < before.length && same < after.length && before[same] === after[same]) same += 1;
        open.want = after.slice(0, same).join("");
        open.key = { paste: after.slice(same).join("") };
        segments.push({ want: "", key: null, waiters: [] });
        const done = new Promise((resolve) => open.waiters.push(resolve));
        void pump();
        return done;
      },
      /** No more input: what was typed still goes out, to this terminal. */
      freeze() {
        frozen = true;
      },
      idle() {
        return !busy && (dead || (segments.length === 1 && segments[0].want === sent));
      },
      failed() {
        return dead;
      },
    };
  }

  // The chat's typeface and size, and the terminal's mono (only monos keep its columns aligned).
  const CHAT_FONTS = ["terminal", "jetbrains", "system", "rounded", "serif"];
  const CHAT_SIZES = ["s", "m", "l"];

  // Phone settings added beside the older ones, each defaulted on its own so a page saved before
  // them (or by the earlier page that had only `liveTyping`) keeps what it had.
  function phonePrefs(saved) {
    const value = saved && typeof saved === "object" ? saved : {};
    return {
      answerStyle: value.answerStyle === "numbers" ? "numbers" : "cards",
      reflow: value.reflow === true,
      liveTyping: value.liveTyping !== false,
      keysLayout: value.keysLayout === "pad" ? "pad" : "strip",
      openIn: value.openIn === "terminal" ? "terminal" : "space",
      chatFont: CHAT_FONTS.includes(value.chatFont) ? value.chatFont : "terminal",
      chatSize: CHAT_SIZES.includes(value.chatSize) ? value.chatSize : "m",
      termFont: value.termFont === "jetbrains" ? "jetbrains" : "system",
    };
  }

  // How much of the terminal's history the page asks for: the screen's worth, more once the reader
  // reaches the top of what it has and there may be more.
  const DEPTHS = [400, 1000, 3000];

  function deeperLines(depth, have) {
    if (!Number.isSafeInteger(have) || have + 2 < depth) return depth;
    return DEPTHS.find((step) => step > depth) ?? depth;
  }

  // Telegram puts its launch data in the address fragment; its initData goes to Terax as a header.
  const INIT_DATA = /^[\x20-\x7e]{1,8192}$/;

  /**
   * What the page was opened with: a pairing code (`#k=`), a terminal (`#leaf=` or `?leaf=`, from a
   * notification or a Telegram alert), the Mac view, Telegram's initData, and whether it came
   * from Terax's Telegram sign-in message (`?tg=1`).
   */
  function readAddress(search, hash) {
    const query = new URLSearchParams(String(search || "").replace(/^\?/, ""));
    const fragment = new URLSearchParams(String(hash || "").replace(/^#/, ""));
    const leafText = fragment.get("leaf") ?? query.get("leaf");
    const key = fragment.get("k");
    const initData = fragment.get("tgWebAppData");
    return {
      key: key && /^[0-9a-f]{64}$/.test(key) ? key : null,
      leaf: leafText && /^\d{1,9}$/.test(leafText) ? Number(leafText) : null,
      view: fragment.get("view") === "mac" ? "mac" : null,
      telegram: initData && INIT_DATA.test(initData) ? initData : null,
      fromTelegram: query.get("tg") === "1" || Boolean(initData),
    };
  }

  /** The one-time pairing code in Terax's answer to a Telegram sign-in, or null. */
  function telegramPairKey(text) {
    try {
      const reply = JSON.parse(text);
      return reply && typeof reply.k === "string" && /^[0-9a-f]{64}$/.test(reply.k) ? reply.k : null;
    } catch {
      return null;
    }
  }

  /** What the page says when Terax refused a Telegram sign-in, by status (0: not reached). */
  function telegramProblem(status) {
    switch (status) {
      case 404:
        return "Telegram sign-in is off in Terax. Turn it on in Phone access on the Mac, or scan the QR code shown there.";
      case 401:
        return "This Telegram sign-in expired or was already used. Close this window and open Terax again from the bot.";
      case 429:
        return "Too many sign-in attempts. Wait a minute, then open Terax again from the bot.";
      case 0:
        return "Could not reach Terax. Check the connection, then open Terax again from the bot.";
      default:
        return "Terax could not sign this phone in. Open Terax again from the bot, or scan the QR code shown in Terax.";
    }
  }

  root.TeraxScreen = {
    lineKinds,
    choices,
    question,
    keysFor,
    wrapRows,
    slices,
    paneGroups,
    paneIcon,
    menuKey,
    menuState,
    menuBlocked,
    answerMenu,
    guardReleased,
    retryIdUsable,
    unsentOffer,
    handOverSubscription,
    menuKeyOf,
    nextHandshakeCounter,
    alertInbox,
    alertProof,
    discardAnswer,
    unsentEdit,
    liveUnsent,
    renewDue,
    alertOnScreen,
    storedNotify,
    recheckDelay,
    macReplies,
    sessionKeys,
    sessionTasks,
    pairingPlan,
    answerKeys,
    reflowLines,
    reflowForPhone,
    typedDelta,
    textChunks,
    liveTyper,
    phonePrefs,
    deeperLines,
    readAddress,
    telegramPairKey,
    telegramProblem,
  };
})(globalThis);
