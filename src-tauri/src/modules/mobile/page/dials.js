// More pictures for the Agents view, beside the orbit, ported from the agent picture concepts and
// driven by the real agents and their real state changes.
//   tiles:    a card per agent in the style of the Mac view, a ring filling with turn time.
//   mosaic:   rows of simple tiles per project, the most urgent agent on the big one.
//   discs:    a card per project holding a flip disc per agent, flipping over when its state changes.
//   atom:     an orbit per state, an electron per agent jumping orbits on a change.
//   droplets: a card per project holding a liquid drop per agent, popping when its state changes.
(function (root) {
  "use strict";

  const SIZE = 340;
  const KX = 170;
  const TAU = Math.PI * 2;
  const PI = Math.PI;
  const DEG = Math.PI / 180;
  const S3 = ["needs", "work", "done"];
  const KH = { needs: [25, 95, 53], work: [156, 84, 42], done: [217, 91, 60], idle: [222, 9, 45] };
  const KCOL = { needs: "#f97316", work: "#10b981", done: "#3b82f6", idle: "#6b7280" };
  const C = { bg: "#101114", fg: "#e6e6e8", muted: "#8b8d96", needs: "#f0a04b", work: "#4ec98b", done: "#5b9cf6", idle: "#5c5e68", exit: "#5c5e68" };
  const SN = { needs: "Needs you", work: "Working", done: "Finished", idle: "Idle", exit: "Exited" };
  const LANE = { needs: "needs", work: "working", done: "ended", idle: "ended" };
  const IDLE_ROW = 24;
  const TONE = { needs: KH.needs, working: KH.work, ended: KH.done };
  const SANS = 'ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif';
  const MONO = 'ui-monospace, "SF Mono", Menlo, Consolas, monospace';
  const FRAME_MS = 33;
  const KINDS = ["tiles", "discs", "droplets", "atom", "mosaic"];
  // Canvas heights at 340 wide: the card designs are 340 by 300, the state pictures 340 by 400.
  // Tiles and discs grow to what they hold.
  const HEIGHT = { atom: 400 };
  const NY = 172;
  const MOSAIC_BOX = { x: 12, y: 8, w: 316 };
  const MOSAIC = { cols: 4, unit: 46, gap: 4, label: 20, section: 10 };
  // Band templates for 1 to 8 tiles, [col, row, w, h] on a grid 4 cells wide: the first tile is
  // the biggest, so the most urgent agent gets it.
  const MOSAIC_BANDS = [
    null,
    [[0, 0, 4, 1]],
    [[0, 0, 2, 1], [2, 0, 2, 1]],
    [[0, 0, 2, 2], [2, 0, 2, 1], [2, 1, 2, 1]],
    [[0, 0, 2, 2], [2, 0, 2, 1], [2, 1, 1, 1], [3, 1, 1, 1]],
    [[0, 0, 2, 2], [2, 0, 1, 1], [3, 0, 1, 1], [2, 1, 1, 1], [3, 1, 1, 1]],
    [[0, 0, 2, 1], [2, 0, 1, 1], [3, 0, 1, 1], [0, 1, 1, 1], [1, 1, 1, 1], [2, 1, 2, 1]],
    [[0, 0, 2, 1], [2, 0, 1, 1], [3, 0, 1, 1], [0, 1, 1, 1], [1, 1, 1, 1], [2, 1, 1, 1], [3, 1, 1, 1]],
    [[0, 0, 1, 1], [1, 0, 1, 1], [2, 0, 1, 1], [3, 0, 1, 1], [0, 1, 1, 1], [1, 1, 1, 1], [2, 1, 1, 1], [3, 1, 1, 1]],
  ];
  const URGENCY = { needs: 0, work: 1, done: 2, idle: 3 };
  const DISC_BOX = { x: 12, y: 12, w: 316 };
  const DISC_CARD = { pad: 12, head: 36, gap: 8, minW: 112 };
  const DISC_RADII = [24, 20, 16, 13, 10];
  const DISC_MAX_H = 420;
  const DISC_FOOT = 34;
  const ORBIT_ROT = { needs: 90 * DEG, work: -30 * DEG, done: 30 * DEG };
  const ORBIT_SPD = { needs: 0.35, work: 1.6, done: 0.6 };
  const INITIALS = { claude: "CL", codex: "CX", antigravity: "AG", cursor: "CU", opencode: "OC", pi: "PI", grok: "GK" };

  const clamp = (value, low, high) => Math.max(low, Math.min(high, value));
  const pulse = (t, speed = 4) => 0.5 + 0.5 * Math.sin(t * speed);
  const ease2 = (t) => (t < 0.5 ? 2 * t * t : 1 - (-2 * t + 2) ** 2 / 2);
  const sum = (list) => list.reduce((total, value) => total + value, 0);

  /** The turn-time scale every design shares: 30 s at 0, two hours at 1, logarithmic between. */
  function lt(secs) {
    if (!(secs > 0)) return 0;
    return clamp((Math.log(secs) - Math.log(30)) / (Math.log(7200) - Math.log(30)), 0, 1);
  }

  /** A turn time as the designs print it: 45s, 12m, 1h05. */
  function ft(secs) {
    const s = Math.max(0, secs || 0);
    if (s < 60) return `${Math.round(s)}s`;
    if (s < 3600) return `${Math.round(s / 60)}m`;
    if (s >= 86400) return `${Math.floor(s / 86400)}d${Math.floor((s % 86400) / 3600)}h`;
    return `${Math.floor(s / 3600)}h${String(Math.round((s % 3600) / 60)).padStart(2, "0")}`;
  }

  function rgba(hex, alpha) {
    const n = Number.parseInt(hex.slice(1), 16);
    return `rgba(${n >> 16},${(n >> 8) & 255},${n & 255},${alpha})`;
  }

  /**
   * The dial's state for an orbit body. Done is a finished turn nobody has checked yet; a checked,
   * exited or closed agent is idle, which no picture counts or draws as done.
   */
  function stateOf(status) {
    if (status === "needs") return "needs";
    if (status === "working") return "work";
    if (status === "done") return "done";
    return "idle";
  }

  /** How an agent is drawn: an idle one that exited is drawn as exited. */
  function viewOf(st, exited) {
    if (st === "idle") return exited ? "exit" : "idle";
    return st;
  }

  /** Two letters for an agent's mark: the known agents' own, else its capitals or first letters. */
  function initialsOf(name) {
    const text = String(name || "");
    const known = INITIALS[text.toLowerCase()];
    if (known) return known;
    const caps = text.match(/[A-Z]/g);
    if (caps && caps.length >= 2) return caps.slice(0, 2).join("");
    return text.replace(/[^A-Za-z0-9]/g, "").slice(0, 2).toUpperCase();
  }

  /**
   * Tiles: cards of 106 by 96 in rows of three, as in the concept, four (at 3/4 size) past nine
   * agents and five (at 0.6) past sixteen. The canvas grows to the rows it needs.
   */
  function tilesLayout(count) {
    const k = count <= 9 ? 1 : count <= 16 ? 0.75 : 0.6;
    const cols = Math.round(3 / k);
    const rows = Math.max(1, Math.ceil(count / cols));
    const cells = [];
    for (let index = 0; index < count; index += 1) {
      cells.push({ x: 11 + (index % cols) * 106 * k, y: 8 + Math.floor(index / cols) * 96 * k });
    }
    return { k, cols, height: Math.round(8 + rows * 96 * k + 4), cells };
  }

  /**
   * Packs blocks ({w, h}) in order into lines no wider than width, gapX apart, each line centred.
   * Returns the lines and each block's x and line, or null when a block is too wide.
   */
  function flow(blocks, width, gapX) {
    const lines = [];
    let line = null;
    for (const [index, block] of blocks.entries()) {
      if (block.w > width + 1e-6) return null;
      if (!line || line.w + gapX + block.w > width + 1e-6) {
        line = { w: block.w, h: block.h, items: [index] };
        lines.push(line);
      } else {
        line.w += gapX + block.w;
        line.h = Math.max(line.h, block.h);
        line.items.push(index);
      }
    }
    const places = [];
    lines.forEach((each, at) => {
      let x = (width - each.w) / 2;
      for (const index of each.items) {
        places[index] = { x, line: at };
        x += blocks[index].w + gapX;
      }
    });
    return { lines, places };
  }

  /** How many tiles each band of a project's n agents holds: bands as even as possible. */
  function mosaicBands(n) {
    if (!(n > 0)) return [];
    const cap = n <= 8 ? 4 : n <= 20 ? 6 : 8;
    const bands = Math.ceil(n / cap);
    const base = Math.floor(n / bands);
    return Array.from({ length: bands }, (_, index) => base + (index < n % bands ? 1 : 0));
  }

  /**
   * Mosaic: per project, in order, a name row and then bands of simple tiles (a big square, wide
   * bars and small squares) filling the full width with no holes, every other band mirrored so
   * the rows interlock. Sizes say nothing about time: the picture's order puts the most urgent
   * agent on a band's first, biggest tile.
   */
  function mosaicLayout(sizes, box = MOSAIC_BOX) {
    const { cols, unit, gap, label, section } = MOSAIC;
    const cw = (box.w - (cols - 1) * gap) / cols;
    const sections = [];
    let y = box.y;
    let band = 0;
    for (const n of sizes) {
      const head = { x: box.x, y, w: box.w, h: label };
      y += label;
      const tiles = [];
      for (const k of mosaicBands(n)) {
        const tpl = MOSAIC_BANDS[k];
        const rows = Math.max(...tpl.map(([, row, , h]) => row + h));
        const mirror = band % 2 === 1;
        for (const [col, row, w, h] of tpl) {
          const at = mirror ? cols - col - w : col;
          tiles.push({ x: box.x + at * (cw + gap), y: y + row * (unit + gap), w: w * cw + (w - 1) * gap, h: h * unit + (h - 1) * gap });
        }
        y += rows * (unit + gap);
        band += 1;
      }
      sections.push({ head, tiles });
      y += section - gap;
    }
    return { sections, bottom: sizes.length ? y - section : box.y };
  }

  /**
   * Flip discs: a card per project, in name order, holding a disc per agent with its name under
   * it. Cards flow into rows (a small project shares a row, a big one takes it whole) and stretch
   * to fill it; discs shrink from radius 24 until the cards fit in DISC_MAX_H.
   */
  function discCards(sizes) {
    const box = DISC_BOX;
    let built = null;
    for (const r of DISC_RADII) {
      built = discCardsAt(sizes, box, r);
      if (built.bottom - box.y <= DISC_MAX_H) return built;
    }
    return built;
  }

  function discCardsAt(sizes, box, r) {
    const { pad, head, gap, minW } = DISC_CARD;
    const px = 2 * r + 14;
    const row = 2 * r + 16;
    const py = row + 8;
    const colsFor = (w) => Math.max(1, Math.floor((w - 2 * pad + 14) / px));
    const heightFor = (n, w) => {
      const rows = Math.ceil(n / colsFor(w));
      return head + rows * row + (rows - 1) * 8 + pad;
    };
    const natural = sizes.map((n) => clamp(2 * pad + n * px - 14, minW, box.w));
    const lines = [];
    let current = null;
    natural.forEach((w, index) => {
      if (!current || current.w + gap + w > box.w + 1e-6) {
        current = { w, items: [index] };
        lines.push(current);
      } else {
        current.w += gap + w;
        current.items.push(index);
      }
    });
    const cards = [];
    const pts = [];
    let y = box.y;
    for (const each of lines) {
      const extra = (box.w - each.w) / each.items.length;
      const widths = each.items.map((index) => natural[index] + extra);
      const h = Math.max(...each.items.map((index, at) => heightFor(sizes[index], widths[at])));
      let x = box.x;
      each.items.forEach((index, at) => {
        const w = widths[at];
        const n = sizes[index];
        const cols = Math.min(n, colsFor(w));
        cards[index] = { x, y, w, h };
        pts[index] = Array.from({ length: n }, (_, j) => {
          const line = Math.floor(j / cols);
          const inLine = Math.min(cols, n - line * cols);
          return { x: x + w / 2 + ((j % cols) - (inLine - 1) / 2) * px, y: y + head + r + line * py };
        });
        x += w + gap;
      });
      y += h + gap;
    }
    return { r, cards, pts, bottom: lines.length ? y - gap : box.y };
  }

  /** A point on a state's orbit in the atom. */
  function orbitPoint(st, th) {
    const r = ORBIT_ROT[st];
    const x = 112 * Math.cos(th);
    const y = 40 * Math.sin(th);
    return [KX + x * Math.cos(r) - y * Math.sin(r), NY + 10 + x * Math.sin(r) + y * Math.cos(r)];
  }

  function hs(h, alpha = 1, dl = 0) {
    return `hsla(${h[0].toFixed(1)},${h[1].toFixed(1)}%,${clamp(h[2] + dl, 0, 100).toFixed(1)}%,${alpha})`;
  }

  function toRgb([h, sat, light]) {
    const s1 = sat / 100;
    const l1 = light / 100;
    const k = (n) => (n + h / 30) % 12;
    const a = s1 * Math.min(l1, 1 - l1);
    return [0, 8, 4].map((n) => l1 - a * Math.max(-1, Math.min(k(n) - 3, 9 - k(n), 1)));
  }

  function toHsl([r, g, b]) {
    const max = Math.max(r, g, b);
    const min = Math.min(r, g, b);
    const light = (max + min) / 2;
    const d = max - min;
    if (!d) return [0, 0, light * 100];
    const sat = d / (1 - Math.abs(2 * light - 1));
    let h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
    h = (h * 60 + 360) % 360;
    return [h, sat * 100, light * 100];
  }

  /** A colour between two, blended in RGB so amber to blue never passes through red or violet. */
  function hmix(a, b, p) {
    if (p <= 0) return a;
    if (p >= 1) return b;
    const x = toRgb(a);
    const y = toRgb(b);
    return toHsl(x.map((value, index) => value + (y[index] - value) * p));
  }

  function near(current, target) {
    let d = (target - current) % TAU;
    if (d > Math.PI) d -= TAU;
    if (d < -Math.PI) d += TAU;
    return current + d;
  }

  function rr(c, x, y, w, h, r) {
    const k = Math.max(0, Math.min(r, w / 2, h / 2));
    c.beginPath();
    c.moveTo(x + k, y);
    c.arcTo(x + w, y, x + w, y + h, k);
    c.arcTo(x + w, y + h, x, y + h, k);
    c.arcTo(x, y + h, x, y, k);
    c.arcTo(x, y, x + w, y, k);
    c.closePath();
  }

  function check(c, x, y, s, color) {
    c.strokeStyle = color;
    c.lineWidth = 1.8;
    c.lineCap = "round";
    c.lineJoin = "round";
    c.beginPath();
    c.moveTo(x - s, y);
    c.lineTo(x - s * 0.25, y + s * 0.7);
    c.lineTo(x + s, y - s * 0.7);
    c.stroke();
    c.lineCap = "butt";
  }

  function txt(c, s, x, y, color, size = 10, align = "center", font = SANS, weight = 600) {
    c.font = `${weight} ${size}px ${font}`;
    c.textAlign = align;
    c.textBaseline = "middle";
    c.fillStyle = color;
    c.fillText(s, x, y);
    return c.measureText(s).width;
  }

  /** Text cut with an ellipsis to fit width at the given font. */
  function fit(c, value, width, font) {
    const text = String(value ?? "");
    c.font = font;
    if (c.measureText(text).width <= width) return text;
    let n = text.length;
    while (n > 0 && c.measureText(`${text.slice(0, n)}…`).width > width) n -= 1;
    return n ? `${text.slice(0, n)}…` : "";
  }

  class Dial {
    /** handlers: pick(key), project(name), lane(name). */
    constructor(host, handlers) {
      this.host = host;
      this.handlers = handlers;
      this.kind = null;
      this.agents = new Map();
      this.counts = { needs: 0, work: 0, done: 0, idle: 0 };
      this.view = { focus: null, project: null, sun: { count: 0, label: "", kind: "" } };
      this.store = {};
      this.waves = [];
      this.hits = [];
      this.active = false;
      this.frame = 0;
      this.last = 0;
      this.scale = 1;
      this.h = SIZE;
      this.busy = false;
      this.reduced = root.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;

      host.classList.add("dial");
      this.canvas = document.createElement("canvas");
      this.canvas.className = "dial-canvas";
      this.canvas.setAttribute("role", "img");
      host.append(this.canvas);
      this.c = this.canvas.getContext("2d");
      this.canvas.addEventListener("click", (event) => this.tap(event));
      root.addEventListener?.("resize", () => this.draw(0));
    }

    heightOf(kind) {
      if (kind === "tiles") return tilesLayout(this.agents.size - this.counts.idle).height + (this.counts.idle ? IDLE_ROW : 0);
      if (kind === "discs" || kind === "droplets") return this.discsLayout().bottom + 6 + (this.counts.idle ? IDLE_ROW : 0) + DISC_FOOT;
      if (kind === "mosaic") return Math.max(this.mosaicLay().bottom, 90) + 6 + (this.counts.idle ? IDLE_ROW : 0) + 4;
      return HEIGHT[kind] ?? SIZE;
    }

    fit() {
      const width = this.host.clientWidth;
      if (!width) return false;
      this.h = this.heightOf(this.kind);
      const side = Math.min(width, 400);
      const px = Math.round(side * Math.min(3, root.devicePixelRatio || 1));
      const py = Math.round((px * this.h) / SIZE);
      if (this.canvas.width !== px || this.canvas.height !== py) {
        this.canvas.width = px;
        this.canvas.height = py;
      }
      const tall = `${(side * this.h) / SIZE}px`;
      this.canvas.style.width = `${side}px`;
      this.canvas.style.height = tall;
      this.host.style.height = tall;
      this.scale = px / SIZE;
      return true;
    }

    setKind(kind) {
      const next = KINDS.includes(kind) ? kind : "tiles";
      if (next === this.kind) return;
      this.kind = next;
      this.waves = [];
      for (const agent of this.agents.values()) {
        agent.fired = true;
        agent.slotFired = true;
      }
      this.draw(0);
      this.run();
    }

    /** bodies: the orbit's bodies. view: {focus, project, sun: {count, label, kind}}. */
    update(bodies, view) {
      const now = performance.now() / 1000;
      this.view = view;
      const counts = { needs: 0, work: 0, done: 0, idle: 0 };
      const seen = new Set();
      for (const body of bodies) {
        const st = stateOf(body.status);
        const slot = st;
        counts[slot] += 1;
        seen.add(body.key);
        let agent = this.agents.get(body.key);
        if (!agent) {
          agent = { key: body.key, st, prev: st, since: -99, fired: true, slot, slotPrev: slot, slotSince: -99, slotFired: true };
          this.agents.set(body.key, agent);
        } else {
          if (agent.st !== st) {
            agent.prev = agent.st;
            agent.st = st;
            agent.since = now;
            agent.fired = false;
          }
          if (agent.slot !== slot) {
            agent.slotPrev = agent.slot;
            agent.slot = slot;
            agent.slotSince = now;
            agent.slotFired = false;
          }
        }
        agent.project = body.project;
        agent.label = body.label;
        agent.name = body.name || "Agent";
        agent.initials = initialsOf(agent.name);
        agent.ask = body.ask || null;
        agent.files = Number.isFinite(body.files) ? body.files : null;
        agent.worked = body.worked ?? 0;
        agent.base = body.base ?? null;
        agent.exited = body.exited === true;
        agent.subagents = body.subagents ?? 0;
      }
      for (const key of [...this.agents.keys()]) if (!seen.has(key)) this.agents.delete(key);
      this.counts = counts;
      this.canvas.setAttribute("aria-label", `${counts.needs} need you, ${counts.work} working, ${counts.done} done, ${counts.idle} idle`);
      this.draw(0);
      this.run();
    }

    setActive(on) {
      this.active = on;
      this.run();
    }

    run() {
      const go = this.active && !this.reduced && this.agents.size > 0;
      if (go && !this.frame) {
        this.last = 0;
        this.frame = requestAnimationFrame((time) => this.tick(time));
      }
      if (!go && this.frame) {
        cancelAnimationFrame(this.frame);
        this.frame = 0;
      }
    }

    tick(time) {
      this.frame = 0;
      if (!this.active || this.agents.size === 0) return;
      if (!this.last || time - this.last >= FRAME_MS) {
        const dt = this.last ? Math.min(0.05, (time - this.last) / 1000) : 0;
        this.last = time;
        this.draw(dt);
        // Nothing left to move: sleep until the next update, tap or kind change.
        if (!this.busy) return;
      }
      this.frame = requestAnimationFrame((next) => this.tick(next));
    }

    tap(event) {
      const rect = this.canvas.getBoundingClientRect();
      if (!rect.width) return;
      const x = ((event.clientX - rect.left) / rect.width) * SIZE;
      const y = ((event.clientY - rect.top) / rect.height) * this.h;
      let best = null;
      for (const hit of this.hits) {
        const d = hit.w ? (x >= hit.x && x <= hit.x + hit.w && y >= hit.y && y <= hit.y + hit.h ? 0 : Infinity) : Math.hypot(hit.x - x, hit.y - y);
        if (d > (hit.r ?? 0)) continue;
        // A backdrop (a whole project card) takes a tap only when nothing on it does.
        const rank = (hit.back ? 1e6 : 0) + d;
        if (!best || rank < best.rank) best = { ...hit, rank };
      }
      if (!best) return;
      if (best.key) this.handlers.pick(best.key);
      else if (best.project) this.handlers.project(best.project);
      else if (best.lane) this.handlers.lane(best.lane);
    }

    spring(s, key, target, dt, k = 180, d = 13) {
      const v = `${key}v`;
      if (s[key] === undefined || this.reduced) {
        s[key] = target;
        s[v] = 0;
        return;
      }
      let steps = Math.max(1, Math.ceil(dt / 0.012));
      const h = dt / steps;
      while (steps-- > 0 && h > 0) {
        s[v] += (k * (target - s[key]) - d * s[v]) * h;
        s[key] += s[v] * h;
      }
      if (Math.abs(s[v]) > 1e-3 || Math.abs(target - s[key]) > 1e-3) this.busy = true;
      else {
        s[key] = target;
        s[v] = 0;
      }
    }

    /** Progress of a timed effect that started at t0, 1 once over (and always under reduced motion). */
    prog(t, t0, dur) {
      if (this.reduced) return 1;
      const u = clamp((t - t0) / dur, 0, 1);
      if (u < 1) this.busy = true;
      return u;
    }

    /** The agent's colour in the state pictures, easing from its old state's into its new one. */
    tint(agent, t) {
      return hmix(KH[agent.slotPrev], KH[agent.slot], ease2(this.prog(t, agent.slotSince, 0.65)));
    }

    /** The state pictures' arrivals: once per move between the three states, delay after it. */
    landings(t, delay, land) {
      for (const agent of this.agents.values()) {
        if (agent.slotFired) continue;
        if (t - agent.slotSince < delay) {
          this.busy = true;
          continue;
        }
        agent.slotFired = true;
        if (!this.reduced) land(agent);
      }
    }

    /** Idle agents in key order. */
    idle() {
      return [...this.agents.values()].filter((agent) => agent.st === "idle").sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
    }

    /**
     * Idle agents as one small row centred on y: how many, then a mark each (nine at most, dashed
     * when the agent exited), each tappable like its card.
     */
    idleRow(c, y) {
      const list = this.idle();
      if (!list.length) return;
      const shown = list.slice(0, 9);
      const more = list.length - shown.length;
      const label = `${list.length} idle`;
      c.font = `600 9px ${SANS}`;
      const lw = c.measureText(label).width;
      let x = KX - (lw + 10 + shown.length * 20 + (more ? 20 : 0)) / 2;
      txt(c, label, x, y + 0.5, C.muted, 9, "left", SANS, 600);
      this.hits.push({ x: x + lw / 2, y, r: Math.max(14, lw / 2 + 4), lane: LANE.idle });
      x += lw + 18;
      for (const a of shown) {
        c.globalAlpha = this.dimmed(a) ? 0.25 : 1;
        c.lineWidth = 1;
        if (a.exited) c.setLineDash([2, 2]);
        this.dot(c, x, y, 8, "#17181c", this.view.focus === a.key ? "rgba(255,255,255,0.85)" : "rgba(255,255,255,0.24)");
        c.setLineDash([]);
        txt(c, a.initials, x, y + 0.5, C.muted, 6.5, "center", MONO, 700);
        this.hits.push({ x, y, r: 10, key: a.key });
        x += 20;
      }
      c.globalAlpha = 1;
      if (more) txt(c, `+${more}`, x - 6, y + 0.5, C.muted, 8.5, "left", MONO, 600);
    }

    /** Projects in name order, each with its agents in key order; idle agents have their own row. */
    groups() {
      const byProject = new Map();
      for (const agent of this.agents.values()) {
        if (agent.st === "idle") continue;
        const list = byProject.get(agent.project) ?? [];
        list.push(agent);
        byProject.set(agent.project, list);
      }
      const order = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
      return [...byProject]
        .sort((a, b) => order(a[0], b[0]))
        .map(([project, agents]) => ({ project, agents: agents.sort((a, b) => order(a.key, b.key)) }));
    }

    dimmed(agent) {
      const { focus, project } = this.view;
      return (focus && focus !== agent.key) || (project && project !== agent.project);
    }

    /** Seconds of the agent's turn: live for a working agent, else what it reported. */
    secs(agent) {
      if (agent.st === "work" && agent.base) return Math.max(0, (Date.now() - agent.base) / 1000);
      return (agent.worked || 0) / 1000;
    }

    draw(dt) {
      if (!this.kind || !this.fit()) return;
      const c = this.c;
      const t = performance.now() / 1000;
      c.setTransform(this.scale, 0, 0, this.scale, 0, 0);
      c.clearRect(0, 0, SIZE, this.h);
      this.hits = [];
      const always = this.kind === "atom" || this.kind === "droplets";
      this.busy = this.counts.needs > 0 || this.counts.work > 0 || (always && this.agents.size > 0);
      const s = this.store[this.kind] ?? (this.store[this.kind] = { dt: 0 });
      s.dt = dt;
      c.save();
      try {
        this[this.kind](c, s, t, dt);
      } finally {
        c.restore();
        c.shadowBlur = 0;
        c.globalAlpha = 1;
        c.setLineDash([]);
      }
      this.drawWaves(c, t);
    }

    /** The card designs' plain page. */
    paper(c) {
      c.fillStyle = C.bg;
      c.fillRect(0, 0, SIZE, this.h);
    }

    tiles(c, s, t) {
      this.paper(c);
      const list = this.groups().flatMap((group) => group.agents);
      const layout = tilesLayout(list.length);
      this.idleRow(c, layout.height + IDLE_ROW / 2 - 2);
      if (!list.length) {
        txt(c, this.counts.idle ? "No active agents" : "No agents", KX, layout.height / 2, C.muted, 10, "center", SANS, 600);
        return;
      }
      list.forEach((a, i) => {
        const at = layout.cells[i];
        const v = viewOf(a.st, a.exited);
        const k = C[v];
        const secs = this.secs(a);
        const f = v === "exit" ? 0 : lt(secs);
        c.save();
        c.translate(at.x, at.y);
        c.scale(layout.k, layout.k);
        c.globalAlpha = this.dimmed(a) ? 0.25 : 1;
        rr(c, 3, 3, 100, 88, 12);
        c.fillStyle = v === "needs" ? "#241b10" : "#17181c";
        c.fill();
        if (v === "needs") {
          c.strokeStyle = rgba(k, 0.4 + 0.5 * pulse(t, 5));
          c.lineWidth = 1.2;
          c.stroke();
        }
        if (this.view.focus === a.key) {
          rr(c, 1, 1, 104, 92, 13);
          c.strokeStyle = "rgba(255,255,255,0.85)";
          c.lineWidth = 1.6;
          c.stroke();
        }
        rr(c, 3, 3, 100, 88, 12);
        c.clip();
        const rx = 25;
        const ry = 26;
        c.lineWidth = 3.2;
        this.dot(c, rx, ry, 13, null, "#2a2c33");
        if (f) {
          c.strokeStyle = rgba(k, v === "done" ? 0.6 : 1);
          c.lineCap = "round";
          c.beginPath();
          c.arc(rx, ry, 13, -TAU / 4, -TAU / 4 + f * TAU);
          c.stroke();
        }
        if (v === "work") {
          c.strokeStyle = "rgba(255,255,255,0.55)";
          c.beginPath();
          const head = -TAU / 4 + ((t * 0.45 + i * 0.13) % 1) * f * TAU;
          c.arc(rx, ry, 13, head, head + 0.25);
          c.stroke();
        }
        c.lineCap = "butt";
        txt(c, a.initials, rx, ry + 0.5, v === "exit" ? C.muted : C.fg, 8.5, "center", MONO, 700);
        if (secs > 0) txt(c, ft(secs), 94, 21, k, 13, "right", MONO, 700);
        txt(c, v === "needs" ? "needs you" : SN[v].toLowerCase(), 94, 35, k, 7.5, "right", SANS, 600);
        txt(c, a.name, 12, 60, v === "exit" ? C.muted : C.fg, 10, "left", SANS, 700);
        if (v === "needs" && a.ask) txt(c, a.ask, 12, 74, k, 7.5, "left", MONO, 600);
        else txt(c, a.project + (a.subagents ? ` · ${a.subagents} sub` : ""), 12, 74, C.muted, 8, "left", SANS, 500);
        c.restore();
        this.hits.push({ x: at.x + 3 * layout.k, y: at.y + 3 * layout.k, w: 100 * layout.k, h: 88 * layout.k, r: 0, key: a.key });
      });
    }

    /** The mosaic's sections for the current projects, rebuilt only when their sizes change. */
    mosaicLay() {
      const sizes = this.groups().map((group) => group.agents.length);
      const key = sizes.join(",");
      if (this.mosaicKey !== key) {
        this.mosaicKey = key;
        this.mosaicCache = mosaicLayout(sizes);
      }
      return this.mosaicCache;
    }

    mosaic(c, s, t) {
      this.paper(c);
      const groups = this.groups();
      const layout = this.mosaicLay();
      const bottom = Math.max(layout.bottom, 90);
      this.idleRow(c, bottom + 6 + IDLE_ROW / 2);
      if (!groups.length) {
        txt(c, this.counts.idle ? "No active agents" : "No agents", KX, bottom / 2 + 4, C.muted, 10, "center", SANS, 600);
        return;
      }
      let order = 0;
      groups.forEach((group, gi) => {
        const { head, tiles } = layout.sections[gi];
        c.globalAlpha = this.view.project && this.view.project !== group.project ? 0.35 : 1;
        this.sectionHead(c, head, group);
        c.globalAlpha = 1;
        const agents = [...group.agents].sort((a, b) => URGENCY[a.st] - URGENCY[b.st] || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
        agents.forEach((a, j) => {
          this.mosaicTile(c, t, a, tiles[j], order);
          order += 1;
        });
      });
    }

    /** A project's name over its tiles, with how many of its agents are in each state. */
    sectionHead(c, head, group) {
      const y = head.y + head.h / 2 - 1;
      const marks = S3.map((st) => [st, group.agents.filter((a) => a.st === st).length]).filter(([, n]) => n);
      c.font = `700 8.5px ${MONO}`;
      const widths = marks.map(([, n]) => c.measureText(String(n)).width + 11);
      let x = head.x + head.w - 2 - sum(widths) - 6 * Math.max(0, marks.length - 1);
      marks.forEach(([st, n], index) => {
        this.dot(c, x + 3, y, 2.5, KCOL[st]);
        txt(c, String(n), x + 8, y + 0.5, C.muted, 8.5, "left", MONO, 700);
        x += widths[index] + 6;
      });
      const room = head.w - 14 - sum(widths) - 6 * marks.length;
      const picked = this.view.project === group.project;
      const w = txt(c, fit(c, group.project, room, `700 9.5px ${SANS}`), head.x + 2, y + 0.5, picked ? C.fg : "#b9bcc6", 9.5, "left", SANS, 700);
      this.hits.push({ x: head.x, y: head.y, w: Math.max(w + 20, head.w / 2), h: head.h, r: 0, project: group.project });
    }

    /** One agent's tile: name, then its question, time and state as the tile's size allows. */
    mosaicTile(c, t, a, tile, order) {
      const { x, y, w: tw, h } = tile;
      const v = viewOf(a.st, a.exited);
      const k = C[v];
      const secs = this.secs(a);
      const focus = this.view.focus === a.key;
      c.save();
      c.globalAlpha = this.dimmed(a) ? 0.25 : 1;
      rr(c, x, y, tw, h, 8);
      c.fillStyle = rgba(k, v === "needs" ? 0.26 + 0.18 * pulse(t, 5) : v === "done" ? 0.13 : 0.2);
      c.fill();
      c.strokeStyle = focus ? "rgba(255,255,255,0.85)" : rgba(k, v === "done" ? 0.7 : 0.9);
      c.lineWidth = focus ? 1.8 : 1.2;
      c.stroke();
      rr(c, x, y, tw, h, 8);
      c.clip();
      if (v === "work") {
        const sx = x - 40 + ((t * 0.35 + order * 0.23) % 1) * (tw + 80);
        c.beginPath();
        c.moveTo(sx, y + h);
        c.lineTo(sx + 18, y + h);
        c.lineTo(sx + 18 + h * 0.5, y);
        c.lineTo(sx + h * 0.5, y);
        c.closePath();
        c.fillStyle = "rgba(255,255,255,0.06)";
        c.fill();
      }
      const state = v === "needs" ? "needs you" : v === "done" ? "finished" : "working";
      const detail = v === "needs" && a.ask ? a.ask : v === "work" && a.files != null ? `${a.files} files` : state;
      const subs = a.subagents ? ` +${a.subagents}` : "";
      const markX = x + tw - 13;
      if (v === "done") check(c, markX, y + 15, 3.5, k);
      else if (v === "needs") this.dot(c, markX, y + 15, 3 + pulse(t, 5) * 1.5, k);
      else this.spinner(c, markX, y + 15, 4.5, k, t, order);
      txt(c, fit(c, a.name, tw - 32, `700 10px ${SANS}`), x + 10, y + 15.5, C.fg, 10, "left", SANS, 700);
      const dfont = v === "needs" ? MONO : SANS;
      if (h >= 80) {
        if (secs > 0) txt(c, fit(c, ft(secs), tw - 20, `700 17px ${MONO}`), x + 10, y + 40, k, 17, "left", MONO, 700);
        txt(c, fit(c, detail + subs, tw - 20, `600 8px ${dfont}`), x + 10, y + 61, v === "needs" ? k : C.muted, 8, "left", dfont, 600);
        if (v === "needs" && a.ask) txt(c, fit(c, a.project, tw - 20, `500 8px ${SANS}`), x + 10, y + h - 13, C.muted, 8, "left", SANS, 500);
      } else {
        const time = secs > 0 ? ft(secs) : "";
        const tail = time ? ` · ${time}` : "";
        const line2 = v === "needs" ? detail : tw < 120 && time ? `${time}${subs}` : `${detail}${subs}${tail}`;
        txt(c, fit(c, line2, tw - 20, `600 8px ${dfont}`), x + 10, y + 32, v === "needs" ? k : C.muted, 8, "left", dfont, 600);
      }
      c.restore();
      this.hits.push({ x, y, w: tw, h, r: 0, key: a.key });
    }

    /** A small turning arc, the working mark. */
    spinner(c, x, y, r, color, t, i) {
      c.lineWidth = 1.6;
      this.dot(c, x, y, r, null, rgba(color, 0.25));
      c.strokeStyle = color;
      c.lineCap = "round";
      c.beginPath();
      c.arc(x, y, r, t * 4 + i, t * 4 + i + 1.9);
      c.stroke();
      c.lineCap = "butt";
    }

    /** The state pictures' navy ground. */
    navy(c) {
      const g = c.createRadialGradient(KX, 110, 10, KX, NY, 280);
      g.addColorStop(0, "#162038");
      g.addColorStop(0.6, "#0a0f1b");
      g.addColorStop(1, "#05070c");
      c.fillStyle = g;
      c.fillRect(0, 0, SIZE, this.h);
    }

    /** The state pictures' panel: a dark rounded tile on the dial's navy. */
    panel(c) {
      this.navy(c);
      rr(c, 26, 22, 288, 322, 62);
      const g2 = c.createLinearGradient(0, 22, 0, 344);
      g2.addColorStop(0, "#141c30");
      g2.addColorStop(1, "#0a0e19");
      c.fillStyle = g2;
      c.fill();
      c.strokeStyle = "rgba(255,255,255,0.09)";
      c.lineWidth = 1;
      c.stroke();
    }

    /** The counts under a state picture, each tappable to its lane; idle agents only when any. */
    caption(c, y, idle = true) {
      const items = [
        ["needs", "need you"],
        ["work", "working"],
        ["done", "done"],
      ];
      if (idle && this.counts.idle) items.push(["idle", "idle"]);
      c.font = `600 9px ${SANS}`;
      const ws = items.map(([st, label]) => c.measureText(`${this.counts[st]} ${label}`).width + 10);
      let x = KX - (sum(ws) + 28) / 2;
      items.forEach(([st, label], index) => {
        this.dot(c, x + 3, y, 3, KCOL[st]);
        txt(c, `${this.counts[st]} ${label}`, x + 10, y + 0.5, C.muted, 9, "left", SANS, 600);
        this.hits.push({ x: x + ws[index] / 2, y, r: Math.max(14, ws[index] / 2), lane: LANE[st] });
        x += ws[index] + 14;
      });
    }

    glowDot(c, x, y, r, h, glow = 12, alpha = 1, dl = 0) {
      c.shadowColor = hs(h);
      c.shadowBlur = glow * this.scale;
      this.dot(c, x, y, r, hs(h, alpha, dl));
      c.shadowBlur = 0;
    }

    bigNum(c, n, x, y, st, size = 19) {
      txt(c, String(n), x, y, n ? hs(KH[st], 1, 12) : "rgba(255,255,255,0.2)", size, "center", SANS, 700);
      this.hits.push({ x, y, r: 16, lane: LANE[st] });
    }

    /** The flip discs' cards for the current projects, rebuilt only when their sizes change. */
    discsLayout() {
      const groups = this.groups();
      const key = groups.map((group) => `${group.project}:${group.agents.length}`).join("|");
      if (this.discKey !== key) {
        this.discKey = key;
        this.discLay = groups.length ? discCards(groups.map((group) => group.agents.length)) : { r: 24, cards: [], pts: [], bottom: DISC_BOX.y + 96 };
      }
      return this.discLay;
    }

    discs(c, s, t) {
      s.cnt = s.cnt ?? {};
      s.seen = s.seen ?? {};
      this.cardPicture(c, s, t, "flipDisc");
    }

    droplets(c, s, t) {
      this.cardPicture(c, s, t, "droplet");
    }

    /** A card per project, a piece per agent (flip disc or droplet), with idle agents and counts. */
    cardPicture(c, s, t, piece) {
      this.navy(c);
      const groups = this.groups();
      const layout = this.discsLayout();
      const at = new Map();
      groups.forEach((group, gi) => group.agents.forEach((a, j) => at.set(a.key, layout.pts[gi][j])));
      this.landings(t, 0.3, (a) => {
        const p = at.get(a.key);
        if (p) this.waves.push({ at: t, x: p.x, y: p.y, h: KH[a.slot] });
        if (piece === "droplet") s[`d${a.key}v`] = (s[`d${a.key}v`] ?? 0) + 3.2;
      });
      if (!groups.length) {
        txt(c, this.counts.idle ? "No active agents" : "No agents", KX, (DISC_BOX.y + layout.bottom) / 2, C.muted, 10, "center", SANS, 600);
      }
      let order = 0;
      groups.forEach((group, gi) => {
        const card = layout.cards[gi];
        const picked = this.view.project === group.project;
        c.globalAlpha = this.view.project && !picked ? 0.35 : 1;
        this.discCard(c, card, picked);
        this.cardHead(c, card, group);
        c.globalAlpha = 1;
        group.agents.forEach((a, j) => {
          const p = layout.pts[gi][j];
          this[piece](c, s, t, a, p.x, p.y, layout.r, order);
          order += 1;
        });
      });
      const foot = layout.bottom + 6;
      this.idleRow(c, foot + IDLE_ROW / 2);
      this.caption(c, this.h - DISC_FOOT / 2, false);
    }

    /** A wobbling outline: calm when done, quivering when asking, sloshing while working. */
    blobPath(c, x, y, R, wob, ph) {
      c.beginPath();
      for (let q = 0; q <= 48; q += 1) {
        const th = (q / 48) * TAU;
        const r = R + wob * (Math.sin(th * 3 + ph) * 2.4 + Math.sin(th * 5 - ph * 0.7) * 1.5);
        if (q) c.lineTo(x + Math.cos(th) * r, y + Math.sin(th) * r);
        else c.moveTo(x + Math.cos(th) * r, y + Math.sin(th) * r);
      }
      c.closePath();
    }

    /**
     * One agent's droplet and its name: liquid in its state's colour, easing to the new colour and
     * popping when the state changes; bubbles rise in it while it works.
     */
    droplet(c, s, t, a, x, y, r, i) {
      const key = `d${a.key}`;
      this.spring(s, key, 1, s.dt, 160, 8);
      const st = a.slot;
      const h = this.tint(a, t);
      const u = r / 31;
      const R = r * clamp(s[key], 0.6, 1.5) * (st === "needs" ? 1 + 0.05 * pulse(t, 5) : 1);
      const wob = (st === "work" ? 1 : st === "needs" ? 0.6 : 0.2) * u;
      const ph = t * (st === "work" ? 2.2 : 1.2) + i * 1.7;
      c.globalAlpha = this.dimmed(a) ? 0.25 : 1;
      if (this.view.focus === a.key) {
        c.lineWidth = 1.4;
        this.dot(c, x, y, r + 6 * u, null, "rgba(255,255,255,0.85)");
      }
      this.blobPath(c, x, y, R, wob, ph);
      const g = c.createRadialGradient(x - R * 0.35, y - R * 0.4, R * 0.1, x, y, R * 1.1);
      g.addColorStop(0, hs(h, 1, 24));
      g.addColorStop(0.55, hs(h, 1));
      g.addColorStop(1, hs(h, 1, -16));
      c.shadowColor = hs(h);
      c.shadowBlur = (st === "needs" ? 10 + 10 * pulse(t, 5) : st === "done" ? 5 : 12) * this.scale * u;
      c.fillStyle = g;
      c.fill();
      c.shadowBlur = 0;
      if (st === "work" && !this.reduced) {
        c.save();
        this.blobPath(c, x, y, R, wob, ph);
        c.clip();
        for (let b = 0; b < 3; b += 1) {
          const p = (t * 0.45 + b / 3 + i * 0.13) % 1;
          const bx = x + (b - 1) * R * 0.36 + Math.sin(t * 2 + b + i) * R * 0.06;
          const by = y + R * 0.7 - p * R * 1.4;
          this.dot(c, bx, by, R * (0.07 + 0.03 * (1 - p)), `rgba(255,255,255,${0.5 * (1 - p)})`);
        }
        c.restore();
      }
      c.beginPath();
      c.ellipse(x - R * 0.32, y - R * 0.48, R * 0.28, R * 0.13, -0.5, 0, TAU);
      c.fillStyle = "rgba(255,255,255,0.45)";
      c.fill();
      c.save();
      c.translate(x, y);
      c.scale(u, u);
      c.lineCap = "round";
      c.lineJoin = "round";
      if (st === "needs") {
        c.font = `800 28px ${SANS}`;
        c.textAlign = "center";
        c.textBaseline = "middle";
        c.fillStyle = "#1a0a02";
        c.fillText("?", 0, 3);
      } else if (st === "done") {
        c.strokeStyle = "#06142e";
        c.lineWidth = 4.2;
        c.beginPath();
        c.moveTo(-10, 2);
        c.lineTo(-3, 9);
        c.lineTo(11, -6);
        c.stroke();
      }
      c.restore();
      const label = fit(c, a.name, 2 * r + 12, `600 8.5px ${SANS}`);
      txt(c, label, x, y + r + 10, st === "needs" ? C.needs : C.muted, 8.5, "center", SANS, 600);
      c.globalAlpha = 1;
      this.hits.push({ x: x - r - 6, y: y - r - 6, w: 2 * r + 12, h: 2 * r + 22, r: 0, key: a.key });
    }

    /** A project's card, in the panel's own gradient. */
    discCard(c, card, picked) {
      rr(c, card.x, card.y, card.w, card.h, 18);
      const g = c.createLinearGradient(0, card.y, 0, card.y + card.h);
      g.addColorStop(0, "#141c30");
      g.addColorStop(1, "#0a0e19");
      c.fillStyle = g;
      c.fill();
      c.strokeStyle = picked ? "rgba(255,255,255,0.4)" : "rgba(255,255,255,0.09)";
      c.lineWidth = 1;
      c.stroke();
    }

    /** The card's header: the project's name, and how many of its agents are in each state. */
    cardHead(c, card, group) {
      const y = card.y + 17;
      const marks = S3.map((st) => [st, group.agents.filter((a) => a.st === st).length]).filter(([, n]) => n);
      c.font = `700 9px ${MONO}`;
      const widths = marks.map(([, n]) => c.measureText(String(n)).width + 12);
      let x = card.x + card.w - 14 - sum(widths) - 6 * Math.max(0, marks.length - 1);
      marks.forEach(([st, n], index) => {
        this.dot(c, x + 3, y, 3, KCOL[st]);
        txt(c, String(n), x + 9, y + 0.5, C.muted, 9, "left", MONO, 700);
        x += widths[index] + 6;
      });
      const room = card.x + card.w - 14 - sum(widths) - 6 * marks.length - (card.x + 14);
      const name = fit(c, group.project, room, `700 10px ${SANS}`);
      txt(c, name, card.x + 14, y + 0.5, this.view.project === group.project ? C.fg : "#c3c7d2", 10, "left", SANS, 700);
      this.hits.push({ x: card.x, y: card.y, w: card.w, h: card.h, r: 0, back: true, project: group.project });
    }

    /** One agent's flip disc and its name, turning over when its state changes. */
    flipDisc(c, s, t, a, x, y, r, i) {
      if (s.cnt[a.key] === undefined) {
        s.cnt[a.key] = 0;
        s.seen[a.key] = a.slotSince;
      }
      if (s.seen[a.key] !== a.slotSince) {
        s.seen[a.key] = a.slotSince;
        s.cnt[a.key] += 1;
      }
      const cnt = s.cnt[a.key];
      this.spring(s, `f${a.key}`, cnt * PI, s.dt, 70, 7.5);
      const f = s[`f${a.key}`];
      const p = f - (cnt - 1) * PI;
      const shown = cnt === 0 || p > PI / 2 ? a.slot : a.slotPrev;
      const sy = Math.max(Math.abs(Math.cos(f)), 0.05);
      const h = KH[shown];
      const u = r / 31;
      const dim = this.dimmed(a) ? 0.25 : 1;
      c.globalAlpha = dim;
      this.dot(c, x, y, r + 4 * u, "rgba(0,0,0,0.35)");
      c.lineWidth = 1;
      this.dot(c, x, y, r + 4 * u, null, this.view.focus === a.key ? "rgba(255,255,255,0.85)" : "rgba(255,255,255,0.07)");
      c.save();
      c.translate(x, y);
      c.scale(u, u * sy);
      const R = 31;
      const g = c.createLinearGradient(0, -R, 0, R);
      g.addColorStop(0, hs(h, 1, 12));
      g.addColorStop(1, hs(h, 1, -12));
      c.shadowColor = hs(h);
      c.shadowBlur = (shown === "needs" ? 10 + 10 * pulse(t, 5) : shown === "done" ? 4 : 11) * this.scale * u;
      c.beginPath();
      c.arc(0, 0, R, 0, TAU);
      c.fillStyle = g;
      c.fill();
      c.shadowBlur = 0;
      c.strokeStyle = hs(h, 0.9, 22);
      c.lineWidth = 1.5;
      c.beginPath();
      c.arc(0, 0, R - 1, 0, TAU);
      c.stroke();
      c.lineCap = "round";
      c.lineJoin = "round";
      if (shown === "work") {
        c.strokeStyle = "rgba(6,16,28,0.25)";
        c.lineWidth = 4;
        c.beginPath();
        c.arc(0, 0, 13, 0, TAU);
        c.stroke();
        c.strokeStyle = "rgba(255,255,255,0.95)";
        c.beginPath();
        c.arc(0, 0, 13, t * 4 + i, t * 4 + i + 1.9);
        c.stroke();
      } else if (shown === "needs") {
        c.font = `800 30px ${SANS}`;
        c.textAlign = "center";
        c.textBaseline = "middle";
        c.fillStyle = "#1a0a02";
        c.fillText("?", 0, 2);
      } else if (shown === "done") {
        c.strokeStyle = "#06142e";
        c.lineWidth = 4.5;
        c.beginPath();
        c.moveTo(-11, 1);
        c.lineTo(-3, 9);
        c.lineTo(12, -8);
        c.stroke();
      } else {
        c.font = `700 17px ${MONO}`;
        c.textAlign = "center";
        c.textBaseline = "middle";
        c.fillStyle = "rgba(230,232,240,0.75)";
        c.fillText(a.initials, 0, 1);
      }
      c.lineCap = "butt";
      c.lineJoin = "miter";
      c.fillStyle = `rgba(0,0,0,${(1 - sy) * 0.55})`;
      c.beginPath();
      c.arc(0, 0, R, 0, TAU);
      c.fill();
      c.restore();
      const label = fit(c, a.name, 2 * r + 12, `600 8.5px ${SANS}`);
      txt(c, label, x, y + r + 10, a.st === "needs" ? C.needs : C.muted, 8.5, "center", SANS, 600);
      c.globalAlpha = 1;
      this.hits.push({ x: x - r - 6, y: y - r - 6, w: 2 * r + 12, h: 2 * r + 22, r: 0, key: a.key });
    }

    atom(c, s, t) {
      this.panel(c);
      const cx = KX;
      const cy = NY + 10;
      for (const st of S3) {
        const n = this.counts[st];
        const h = KH[st];
        c.save();
        c.translate(cx, cy);
        c.rotate(ORBIT_ROT[st]);
        c.beginPath();
        c.ellipse(0, 0, 112, 40, 0, 0, TAU);
        c.restore();
        c.shadowColor = hs(h);
        c.shadowBlur = (n ? 6 : 0) * this.scale;
        c.strokeStyle = hs(h, n ? 0.4 + 0.05 * n : 0.14);
        c.lineWidth = 1.6;
        c.stroke();
        c.shadowBlur = 0;
      }
      this.landings(t, 0.45, (a) => {
        if (s[`x${a.key}`] !== undefined) this.waves.push({ at: t, x: s[`x${a.key}`], y: s[`y${a.key}`], h: KH[a.slot] });
      });
      this.groups()
        .flatMap((group) => group.agents)
        .forEach((a, i) => {
          const st = a.slot;
          const h = this.tint(a, t);
          const pk = `p${a.key}`;
          if (s[pk] === undefined) s[pk] = i * 0.7;
          s[pk] += ORBIT_SPD[st] * s.dt;
          const [tx, ty] = orbitPoint(st, s[pk]);
          this.spring(s, `x${a.key}`, tx, s.dt, 120, 14);
          this.spring(s, `y${a.key}`, ty, s.dt, 120, 14);
          const x = s[`x${a.key}`];
          const y = s[`y${a.key}`];
          const steady = t - a.slotSince > 0.7;
          c.globalAlpha = this.dimmed(a) ? 0.25 : 1;
          if (steady && st !== "needs") {
            for (let j = 5; j >= 1; j -= 1) {
              const [gx, gy] = orbitPoint(st, s[pk] - j * 0.07 * (st === "work" ? 1.4 : 0.7));
              this.dot(c, gx, gy, (st === "work" ? 5 : 3.5) * (1 - j / 7), hs(h, 0.35 * (1 - j / 6)));
            }
          }
          if (st === "needs") {
            const q = (t * 1.1) % 1;
            c.lineWidth = 1.4;
            this.dot(c, x, y, 8 + q * 10, null, hs(h, 1 - q));
          }
          this.glowDot(c, x, y, st === "needs" ? 7.5 + pulse(t, 5) : st === "work" ? 6 : 4.5, h, st === "done" ? 5 : 12, st === "done" ? 0.8 : 1);
          if (st !== "done") this.dot(c, x, y, 2.2, "rgba(255,255,255,0.9)");
          if (this.view.focus === a.key) {
            c.lineWidth = 1.6;
            this.dot(c, x, y, 11, null, "rgba(255,255,255,0.85)");
          }
          c.globalAlpha = 1;
          this.hits.push({ x, y, r: 13, key: a.key });
        });
      const g = c.createRadialGradient(cx, cy, 2, cx, cy, 40);
      g.addColorStop(0, hs(KH.work, 0.35));
      g.addColorStop(1, hs(KH.work, 0));
      this.dot(c, cx, cy, 40, g);
      this.dot(c, cx, cy, 25, "#0d1424");
      c.lineWidth = 1.6;
      this.dot(c, cx, cy, 25, null, "rgba(255,255,255,0.16)");
      txt(c, String(this.counts.work), cx, cy - 2, "#f1f5f9", 22 + 4 * this.pop(t), "center", SANS, 700);
      txt(c, "WORKING", cx, cy + 14, "#64748b", 5.5, "center", SANS, 700);
      this.hits.push({ x: cx, y: cy, r: 25, lane: LANE.work });
      this.bigNum(c, this.counts.needs, cx, cy - 112 - 16, "needs", 17);
      this.bigNum(c, this.counts.work, cx + 112, cy - 70, "work", 17);
      this.bigNum(c, this.counts.done, cx - 112, cy - 70, "done", 17);
      this.caption(c, 380);
    }

    /** The headline pop a state change gives the middle number. */
    pop(t) {
      let pop = 0;
      for (const agent of this.agents.values()) pop = Math.max(pop, 1 - this.prog(t, agent.slotSince, 0.5));
      return pop;
    }

    /** Rings spreading from where something changed. */
    drawWaves(c, t) {
      this.waves = this.waves.filter((wave) => t - wave.at < 0.5);
      if (this.waves.length) this.busy = true;
      for (const wave of this.waves) {
        const u = (t - wave.at) / 0.5;
        c.lineWidth = 2.2 * (1 - u) + 0.4;
        this.dot(c, wave.x, wave.y, 12 + u * 38, null, hs(wave.h, 0.85 * (1 - u), 10));
      }
    }

    dot(c, x, y, r, fill, stroke) {
      c.beginPath();
      c.arc(x, y, Math.max(0, r), 0, TAU);
      if (fill) {
        c.fillStyle = fill;
        c.fill();
      }
      if (stroke) {
        c.strokeStyle = stroke;
        c.stroke();
      }
    }

    /** Text, optionally on a dark outline so it stays readable over rings and glow. */
    text(c, value, x, y, color, size, font, weight, outline = false, align = "center") {
      c.font = `${weight} ${size}px ${font}`;
      c.textAlign = align;
      c.textBaseline = "middle";
      if (outline) {
        c.lineJoin = "round";
        c.lineWidth = 3;
        c.strokeStyle = "#070a12";
        c.strokeText(value, x, y);
      }
      c.fillStyle = color;
      c.fillText(value, x, y);
    }
  }

  root.TeraxDials = {
    Dial,
    KINDS,
    HEIGHT,
    stateOf,
    viewOf,
    initialsOf,
    lt,
    ft,
    hmix,
    tilesLayout,
    mosaicLayout,
    discCards,
    orbitPoint,
    mosaicBands,
  };
})(globalThis);
