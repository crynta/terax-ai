// The Agents view's orbit: the sun in the middle, one ring per project, one planet per agent.
// Distance from the sun is how long the agent's current turn has worked (waiting for you excluded),
// so a ring drifts outward while its agents keep working and a new prompt brings it back in.
// Agents that finished and were checked, or exited, drift slowly on a belt outside every ring.
(function (root) {
  "use strict";

  const SIZE = 340;
  const C = SIZE / 2;
  const SUN = 38;
  const INNER = 66;
  const OUTER = 122;
  const GAP = 26;
  const BELT = 152;
  const BELT_MAX = 8;
  const BELT_LAP_S = 480;
  // Closest two planet centres may come before one makes room, and the most it moves to do so.
  const SPACE = 34;
  /** How far a ring's name keeps from a stopped planet, whose tag sits beside it. */
  const LABEL_CLEAR = 72;
  const LIFT = 22;
  const MOONS = 3;
  // Half the length of the subagent ring's ellipse (rx 27, ry 9), so its dashes meet where the halves join.
  const HALF_RING = 60.14;
  const FRAME_MS = 33;
  const SVG = "http://www.w3.org/2000/svg";
  const ON_RING = new Set(["needs", "working", "done"]);

  /** A ring's radius for a turn that has worked this many minutes: fast at first, then slower. */
  function radiusFor(minutes) {
    return INNER + 18 * Math.log(1 + Math.max(0, minutes) / 2);
  }

  /**
   * Radius per ring from its longest turn. Rings keep the order of their times, stay GAP apart,
   * and are squeezed inside OUTER when they would not fit.
   */
  function ringRadii(rings) {
    const sorted = rings.slice().sort((a, b) => a.minutes - b.minutes || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
    const out = new Map();
    let last = 0;
    for (const ring of sorted) {
      const r = Math.max(radiusFor(ring.minutes), last ? last + GAP : INNER);
      out.set(ring.key, r);
      last = r;
    }
    if (last > OUTER) {
      // Push rings in from the edge, keeping their gaps; only too many rings squeeze the gaps.
      const list = [...out];
      let ceiling = OUTER;
      for (let index = list.length - 1; index >= 0; index -= 1) {
        list[index][1] = Math.min(list[index][1], ceiling);
        ceiling = list[index][1] - GAP;
      }
      const low = list[0][1];
      const top = list[list.length - 1][1];
      for (const [key, r] of list) out.set(key, low < INNER ? INNER + ((r - low) * (top - INNER)) / (top - low) : r);
    }
    return out;
  }

  /** How much ring the trail behind a planet covers, in degrees. */
  function trailDegrees(minutes) {
    return Math.min(110, 6 + 22 * Math.log(1 + Math.max(0, minutes) / 2));
  }

  /** Evenly spaced places on a ring, turning with it. */
  function slots(count, phase) {
    return Array.from({ length: count }, (_, index) => phase + (index * 360) / count);
  }

  function turn(angle) {
    return ((angle % 360) + 360) % 360;
  }

  /** The signed difference a - b, in -180..180. */
  function wrap(degrees) {
    return ((((degrees % 360) + 540) % 360) - 180);
  }

  /**
   * Even places for the planets that move on one ring, given where they are now. They keep their
   * order round the ring and the ring's phase turns to wherever they move least, so a planet that
   * joins or leaves only nudges the others instead of sending them across the ring.
   * Returns the new phase and each planet's slot index.
   */
  function arrange(angles, phase) {
    const count = angles.length;
    if (!count) return { phase, slots: [] };
    const step = 360 / count;
    const order = angles.map((_, index) => index).sort((i, j) => turn(angles[i] - phase) - turn(angles[j] - phase));
    let best = null;
    for (let shift = 0; shift < count; shift += 1) {
      const diffs = order.map((index, k) => wrap(angles[index] - phase - ((k + shift) % count) * step));
      const mean = diffs.reduce((sum, d) => sum + d, 0) / count;
      const cost = diffs.reduce((sum, d) => sum + (d - mean) ** 2, 0);
      if (!best || cost < best.cost - 1e-6) best = { cost, shift, mean };
    }
    const places = [];
    order.forEach((index, k) => {
      places[index] = (k + best.shift) % count;
    });
    return { phase: turn(phase + best.mean), slots: places };
  }

  /** The middle of the widest empty stretch of a ring, where a planet that arrives fits best. */
  function gapAngle(angles, fallback) {
    if (!angles.length) return fallback;
    const sorted = angles.map(turn).sort((a, b) => a - b);
    let widest = -1;
    let middle = fallback;
    sorted.forEach((angle, index) => {
      const next = index + 1 < sorted.length ? sorted[index + 1] : sorted[0] + 360;
      if (next - angle > widest) {
        widest = next - angle;
        middle = turn(angle + widest / 2);
      }
    });
    return middle;
  }

  /**
   * How far each planet moves away from the sun (negative: towards it) so none overlap. Points are
   * at their resting places ({x, y, r, ring, fixed}). On one ring the planet that is moving rises
   * over the one that stopped; on neighbouring rings the two share the room, or the one that is
   * moving takes all of it. Two stopped planets share it too: they keep their angle, never their
   * whole radius.
   */
  function separation(points) {
    const up = points.map(() => 0);
    const down = points.map(() => 0);
    const out = (index, amount, force) => {
      if (force || !points[index].fixed) up[index] = Math.max(up[index], Math.min(LIFT, amount));
    };
    const into = (index, amount, force) => {
      if (force || !points[index].fixed) down[index] = Math.max(down[index], Math.min(LIFT, amount));
    };
    for (let i = 0; i < points.length; i += 1) {
      for (let j = i + 1; j < points.length; j += 1) {
        const a = points[i];
        const b = points[j];
        const d = Math.hypot(a.x - b.x, a.y - b.y);
        if (d >= SPACE) continue;
        const need = SPACE - d;
        if (a.ring === b.ring) {
          out(!a.fixed && b.fixed ? i : j, need + 6);
          continue;
        }
        const outer = a.r >= b.r ? i : j;
        const inner = outer === i ? j : i;
        const stuck = points[outer].fixed && points[inner].fixed;
        const both = stuck || (!points[outer].fixed && !points[inner].fixed);
        out(outer, both ? need / 2 + 2 : need + 2, stuck);
        into(inner, both ? need / 2 + 2 : need + 2, stuck);
      }
    }
    // A planet asked to go both ways follows the bigger need, which is the overlap that is worse.
    return up.map((amount, index) => (amount >= down[index] ? amount : -down[index]));
  }

  /**
   * Degrees each stopped planet turns along its ring to get out of another stopped planet's way.
   * Rings can be closer than two planets, so moving apart radially alone leaves them on each other.
   */
  function spread(points) {
    const turns = points.map(() => 0);
    for (let i = 0; i < points.length; i += 1) {
      for (let j = i + 1; j < points.length; j += 1) {
        const a = points[i];
        const b = points[j];
        if (!a.still || !b.still) continue;
        const d = Math.hypot(a.x - b.x, a.y - b.y);
        if (d >= SPACE) continue;
        const side = wrap(a.angle - b.angle) >= 0 ? 1 : -1;
        const half = (SPACE - d) / 2 + 1;
        turns[i] += (side * half * 180) / (Math.PI * a.r);
        turns[j] -= (side * half * 180) / (Math.PI * b.r);
      }
    }
    return turns;
  }

  function short(ms) {
    const seconds = Math.max(0, Math.floor(ms / 1000));
    if (seconds < 60) return `${seconds}s`;
    const minutes = Math.floor(seconds / 60);
    if (minutes < 60) return `${minutes}m`;
    return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
  }

  function worked(body, now) {
    return body.base != null ? Math.max(0, now - body.base) : Math.max(0, body.worked ?? 0);
  }

  function tagFor(body, now) {
    const time = short(worked(body, now));
    if (body.status === "needs") return body.waitFrom ? `asks ${short(now - body.waitFrom)}` : "asks";
    if (body.status === "done") return `done in ${time}`;
    if (body.status === "belt") return body.restFrom ? `${body.exited ? "left" : "rested"} ${short(now - body.restFrom)} ago` : "resting";
    return time;
  }

  function at(angle, radius) {
    const rad = (angle * Math.PI) / 180;
    return { x: C + radius * Math.sin(rad), y: C - radius * Math.cos(rad) };
  }

  function arc(radius, from, to) {
    const a = at(from, radius);
    const b = at(to, radius);
    const large = to - from > 180 ? 1 : 0;
    return `M${a.x.toFixed(1)} ${a.y.toFixed(1)}A${radius.toFixed(1)} ${radius.toFixed(1)} 0 ${large} 1 ${b.x.toFixed(1)} ${b.y.toFixed(1)}`;
  }

  function node(tag, className, text) {
    const element = document.createElement(tag);
    if (className) element.className = className;
    if (text != null) element.textContent = text;
    return element;
  }

  function svgNode(tag, attributes = {}) {
    const element = document.createElementNS(SVG, tag);
    for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, String(value));
    return element;
  }

  function laneOf(data) {
    return data.status === "belt" ? null : data.project;
  }

  /** Plays the planet's arrival again; also used when it moves between a ring and the belt. */
  function launch(el) {
    el.classList.remove("launching");
    void el.offsetWidth;
    el.classList.add("launching");
    clearTimeout(el.launchTimer);
    el.launchTimer = setTimeout(() => el.classList.remove("launching"), 900);
  }

  class Orbit {
    /** handlers: pick(key), project(name), icon(agentKey) -> svg node. */
    constructor(host, handlers) {
      this.host = host;
      this.handlers = handlers;
      this.bodies = new Map();
      this.rings = new Map();
      this.beltLane = { phase: 0, sig: null, slot: new Map() };
      this.timeView = false;
      this.held = false;
      this.active = false;
      this.frame = 0;
      this.last = 0;
      this.view = { focus: null, project: null };
      this.reduced = root.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;

      host.classList.add("orbit");
      this.stage = node("div", "orbit-stage");
      this.lines = svgNode("svg", { class: "orbit-lines", viewBox: `0 0 ${SIZE} ${SIZE}`, "aria-hidden": "true" });
      this.guides = svgNode("g", { class: "orbit-guides" });
      for (const [minutes, label] of [[5, "5m"], [15, "15m"], [60, "1h"]]) {
        const r = radiusFor(minutes);
        this.guides.append(svgNode("circle", { cx: C, cy: C, r: r.toFixed(1) }));
        const text = svgNode("text", { x: C, y: (C + r + 3.5).toFixed(1) });
        text.textContent = label;
        this.guides.append(text);
      }
      this.ringLayer = svgNode("g", { class: "orbit-rings" });
      this.belt = svgNode("circle", { class: "orbit-belt", cx: C, cy: C, r: BELT });
      this.trails = svgNode("g", { class: "orbit-trails" });
      this.tethers = svgNode("g", { class: "orbit-tethers" });
      this.lines.append(this.guides, this.ringLayer, this.belt, this.trails, this.tethers);
      this.labels = node("div", "orbit-labels");
      this.planets = node("div", "orbit-planets");

      this.sun = node("button", "orbit-sun");
      this.sun.type = "button";
      this.sun.setAttribute("aria-pressed", "false");
      this.sunCount = node("span", "sun-count", "0");
      this.sunLabel = node("span", "sun-label", "");
      this.sun.append(node("span", "sun-glow"), node("span", "sun-flare"), this.sunCount, this.sunLabel);
      this.sun.addEventListener("click", () => {
        this.timeView = !this.timeView;
        this.sun.setAttribute("aria-pressed", String(this.timeView));
        this.host.classList.toggle("times", this.timeView);
        this.draw(0);
      });

      this.stage.append(this.lines, this.labels, this.planets, this.sun);
      // A tap on empty space steps back: the picked planet goes, then the picked project.
      host.addEventListener("click", (event) => {
        if (event.target.closest?.(".orbit-planet, .orbit-label, button")) return;
        this.handlers.clear?.();
      });
      host.append(this.stage);

      // A finger on the system freezes it, so a moving planet stays where you aim.
      const hold = (on) => {
        if (this.held === on) return;
        this.held = on;
        this.host.classList.toggle("held", on);
      };
      this.stage.addEventListener("pointerdown", () => hold(true));
      for (const type of ["pointerup", "pointercancel", "pointerleave"]) {
        this.stage.addEventListener(type, () => hold(false));
      }
      root.addEventListener?.("resize", () => this.fit());
      this.fit();
    }

    fit() {
      const width = this.host.clientWidth;
      if (!width) return;
      const side = Math.min(width, 400);
      const scale = side / SIZE;
      this.host.style.height = `${side}px`;
      this.stage.style.transform = `translateX(${((width - side) / 2).toFixed(1)}px) scale(${scale.toFixed(4)})`;
    }

    /**
     * bodies: [{key, project, status: needs|working|done|belt, agentKey, label, base, worked,
     * waitFrom, restFrom, exited, subagents}]. view: {focus, project, sun: {count, label, kind}}.
     */
    update(bodies, view) {
      this.view = view;
      const seen = new Set();
      const belt = bodies.filter((body) => body.status === "belt").slice(0, BELT_MAX);
      const shown = bodies.filter((body) => body.status !== "belt").concat(belt);
      for (const input of shown) {
        seen.add(input.key);
        let body = this.bodies.get(input.key);
        if (!body) {
          body = this.createBody(input);
          this.bodies.set(input.key, body);
        } else if (laneOf(body.data) !== laneOf(input)) {
          // Changing rings, or going to or leaving the belt: appear at the new place instead of
          // flying across every ring in between.
          body.angle = null;
          body.rad = null;
          body.offset = 0;
          launch(body.el);
        }
        Object.assign(body.data, input);
        this.dress(body);
      }
      for (const [key, body] of this.bodies) {
        if (seen.has(key)) continue;
        this.bodies.delete(key);
        body.el.classList.add("leaving");
        body.trail.remove();
        body.tether.remove();
        setTimeout(() => body.el.remove(), 600);
      }
      const ringKeys = new Set();
      for (const body of this.bodies.values()) if (ON_RING.has(body.data.status)) ringKeys.add(body.data.project);
      for (const key of ringKeys) if (!this.rings.has(key)) this.rings.set(key, this.createRing(key));
      for (const [key, ring] of this.rings) {
        if (ringKeys.has(key)) continue;
        this.rings.delete(key);
        ring.circle.remove();
        ring.label.remove();
      }
      for (const [key, ring] of this.rings) {
        ring.label.classList.toggle("lit", view.project === key);
        ring.label.classList.toggle("dim", !!view.project && view.project !== key);
        ring.circle.classList.toggle("lit", view.project === key);
      }
      this.belt.classList.toggle("on", belt.length > 0);
      const sun = view.sun;
      this.sun.className = `orbit-sun ${sun.kind}`;
      this.sunCount.textContent = String(sun.count);
      this.sunLabel.textContent = sun.label;
      this.sun.setAttribute("aria-label", `${sun.count} ${sun.label}. Tap to show times.`);
      this.fit();
      this.draw(0);
      this.run();
    }

    createBody(input) {
      const el = node("button", "orbit-planet");
      el.type = "button";
      el.addEventListener("click", () => this.handlers.pick(el.dataset.key));
      const moons = node("span", "planet-moons");
      const sphere = node("span", "planet-sphere");
      const front = node("span", "planet-front");
      const count = node("span", "planet-count");
      const check = node("span", "planet-check");
      const tick = svgNode("svg", { viewBox: "0 0 8 8", "aria-hidden": "true" });
      tick.append(svgNode("path", { d: "M1.2 4.2 3.2 6 6.8 2" }));
      check.append(tick);
      const tag = node("span", "planet-tag");
      const access = node("span", "planet-access");
      el.append(moons, sphere, front, count, check, access, tag);
      this.planets.append(el);
      launch(el);
      const trail = svgNode("path", { class: "trail" });
      const tether = svgNode("line", { class: "tether" });
      this.trails.append(trail);
      this.tethers.append(tether);
      return { el, moons, sphere, front, count, access, tag, trail, tether, data: { ...input }, angle: null, rad: SUN, offset: 0, lag: 0, look: "" };
    }

    createRing(key) {
      const circle = svgNode("circle", { class: "ring", cx: C, cy: C, r: INNER });
      this.ringLayer.append(circle);
      const label = node("button", "orbit-label", key);
      label.type = "button";
      label.addEventListener("click", () => this.handlers.project(key));
      this.labels.append(label);
      return { key, circle, label, r: null, phase: Math.random() * 360, sig: null, slot: new Map() };
    }

    /** Classes and contents that change only with the data, not every frame. */
    dress(body) {
      const data = body.data;
      const { focus, project } = this.view;
      const dim = (focus && focus !== data.key) || (project && project !== data.project && data.status !== "belt");
      const subs = data.status === "belt" ? 0 : Math.max(0, data.subagents | 0);
      const look = [data.status, data.agentKey, data.exited, subs, focus === data.key, dim, data.control === true].join("|");
      body.el.dataset.key = data.key;
      body.el.setAttribute("aria-label", data.label);
      body.tether.setAttribute("class", `tether${dim ? " dim" : ""}`);
      if (look === body.look) return;
      body.look = look;
      body.el.className = `orbit-planet ${data.status}${data.exited ? " exited" : ""}${focus === data.key ? " focus" : ""}${dim ? " dim" : ""}${body.el.classList.contains("launching") ? " launching" : ""}`;
      body.sphere.replaceChildren(this.handlers.icon(data.agentKey));
      // Pencil: the phone can drive it from here; eye: it runs elsewhere and is shown only.
      body.access.className = `planet-access ${data.control ? "control" : "view"}`;
      body.access.replaceChildren(this.handlers.icon(data.control ? "pencil" : "eye"));
      body.moons.replaceChildren();
      body.front.replaceChildren();
      body.moons.className = "planet-moons";
      body.count.textContent = "";
      if (subs > 0 && subs <= MOONS) {
        for (let index = 0; index < subs; index += 1) {
          const moon = node("i");
          const angle = (index / subs) * Math.PI * 2;
          moon.style.left = `${(22 + 19 * Math.cos(angle) - 3).toFixed(1)}px`;
          moon.style.top = `${(22 + 19 * Math.sin(angle) - 3).toFixed(1)}px`;
          body.moons.append(moon);
        }
      } else if (subs > MOONS) {
        body.moons.className = "planet-moons ringed";
        // The far half of the ring passes behind the planet and the near half in front of it.
        const step = HALF_RING / Math.ceil(Math.min(subs, 12) / 2);
        for (const [into, d] of [[body.moons, "M5 32A27 9 0 0 1 59 32"], [body.front, "M59 32A27 9 0 0 1 5 32"]]) {
          const svg = svgNode("svg", { viewBox: "0 0 64 64" });
          const path = svgNode("path", { d, transform: "rotate(-18 32 32)" });
          path.style.strokeDasharray = `${(step * 0.55).toFixed(2)} ${(step * 0.45).toFixed(2)}`;
          svg.append(path);
          into.append(svg);
        }
        body.count.textContent = String(subs);
      }
    }

    /** Runs the motion while the view is on screen and has something to move. */
    setActive(on) {
      this.active = on;
      this.run();
    }

    run() {
      const go = this.active && !this.reduced && this.bodies.size > 0;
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
      if (!this.active || this.bodies.size === 0) return;
      if (!this.last || time - this.last >= FRAME_MS) {
        const dt = this.last ? Math.min(0.1, (time - this.last) / 1000) : 0;
        this.last = time;
        this.draw(dt);
      }
      this.frame = requestAnimationFrame((next) => this.tick(next));
    }

    /** One step of the system: dt seconds of motion (0 places new things and moves nothing). */
    draw(dt) {
      const now = Date.now();
      const move = this.held ? 0 : dt;
      // Without motion everything sits where it belongs; otherwise it eases there.
      const settle = (rate) => (this.reduced ? 1 : Math.min(1, move * rate));
      const members = new Map();
      const belt = [];
      for (const body of this.bodies.values()) {
        if (body.data.status === "belt") belt.push(body);
        else {
          const list = members.get(body.data.project) ?? [];
          list.push(body);
          members.set(body.data.project, list);
        }
      }
      const radii = ringRadii(
        [...members].map(([key, list]) => ({ key, minutes: Math.max(...list.map((body) => worked(body.data, now))) / 60000 })),
      );
      // Neighbouring rings put their names on opposite sides, so close rings never stack them.
      const sides = new Map([...radii].sort((a, b) => a[1] - b[1]).map(([key], index) => [key, index % 2 === 1]));
      const stopped = [...this.bodies.values()].filter(
        (body) => body.data.status !== "working" && body.data.status !== "belt" && body.angle != null && body.rad != null,
      );
      for (const [key, ring] of this.rings) {
        const target = radii.get(key) ?? INNER;
        ring.r = ring.r == null ? target : ring.r + (target - ring.r) * settle(2.5);
        // Inner rings turn faster, like planets; the speed follows the radius without a jump.
        ring.phase = (ring.phase + (move * 360) / (22 + (ring.r - INNER) * 0.35)) % 360;
        ring.circle.setAttribute("r", ring.r.toFixed(1));
        // A stopped planet keeps its tag beside it, on this ring or a neighbour, so the name takes a
        // corner no stopped planet is near.
        const corners = sides.get(key) ? [45, -45, 135, -135] : [-45, 45, -135, 135];
        const clear = (d) => {
          const spot = at(d, ring.r);
          return !stopped.some((body) => {
            const other = at(body.angle, body.rad);
            return Math.hypot(spot.x - other.x, spot.y - other.y) < LABEL_CLEAR;
          });
        };
        const deg = corners.find(clear) ?? corners[0];
        const right = deg > 0;
        const corner = at(deg, ring.r);
        ring.label.classList.toggle("right", right);
        ring.label.style.transform = `translate(${corner.x.toFixed(1)}px, ${corner.y.toFixed(1)}px) translate(${right ? "0" : "-100%"}, ${Math.abs(deg) > 90 ? "0" : "-100%"})`;
      }
      this.beltLane.phase = (this.beltLane.phase + (move * 360) / BELT_LAP_S) % 360;

      const placed = [];
      const lanes = [...members].map(([key, list]) => ({ key, lane: this.rings.get(key), list }));
      lanes.push({ key: "belt", lane: this.beltLane, list: belt });
      for (const { key, lane, list } of lanes) {
        list.sort((a, b) => (a.data.key < b.data.key ? -1 : 1));
        const goes = (body) => key === "belt" || body.data.status === "working";
        for (const body of list) {
          if (body.angle != null) continue;
          body.angle = gapAngle(list.filter((other) => other.angle != null).map((other) => other.angle), lane.phase);
        }
        const moving = list.filter(goes);
        const sig = moving.map((body) => body.data.key).join("\n");
        const step = 360 / Math.max(1, moving.length);
        if (sig !== lane.sig) {
          const result = arrange(moving.map((body) => body.angle), lane.phase);
          lane.phase = result.phase;
          lane.sig = sig;
          lane.slot = new Map();
          moving.forEach((body, index) => {
            lane.slot.set(body.data.key, result.slots[index]);
            body.lag = wrap(body.angle - (lane.phase + result.slots[index] * step));
          });
        }
        list.forEach((body, index) => {
          const go = goes(body);
          if (go) {
            // Settles onto its place by shrinking the distance to it, so it turns exactly with the
            // ring once there instead of trailing behind.
            body.lag *= 1 - settle(1.6);
            body.angle = turn(lane.phase + (lane.slot.get(body.data.key) ?? 0) * step + body.lag);
          }
          const home = key === "belt" ? BELT + 3 * Math.sin(now / 2600 + index * 1.7) : lane.r;
          placed.push({ body, home, ring: key, moving: go });
        });
      }

      const points = placed.map((item) => ({
        ...at(item.body.angle, item.home),
        r: item.home,
        angle: item.body.angle,
        ring: item.ring,
        fixed: !item.moving || item.ring === "belt",
        still: !item.moving && item.ring !== "belt",
      }));
      const push = separation(points);
      const turns = spread(points);
      placed.forEach((item, index) => {
        const body = item.body;
        if (turns[index]) body.angle = turn(body.angle + turns[index] * settle(4));
        body.offset += (push[index] - body.offset) * settle(5);
        if (body.rad == null) body.rad = item.home + body.offset;
        body.rad += (item.home + body.offset - body.rad) * settle(3);
        const spot = at(body.angle, body.rad);
        body.el.style.transform = `translate(${(spot.x - 22).toFixed(1)}px, ${(spot.y - 22).toFixed(1)}px)`;
        const tag = tagFor(body.data, now);
        if (body.tag.textContent !== tag) body.tag.textContent = tag;
        // The tag sits beside the planet along its path, so planets on neighbouring rings, which
        // line up along a radius, never put their tags on each other.
        // Belt planets sit near the edge, so theirs points back towards the sun instead.
        const rad = (body.angle * Math.PI) / 180;
        const flip = item.ring === "belt" ? -1 : 1;
        const sideways = item.ring === "belt"
          ? Math.abs(Math.sin(rad)) >= Math.abs(Math.cos(rad))
          : Math.abs(Math.cos(rad)) >= Math.abs(Math.sin(rad));
        const along = sideways
          ? (item.ring === "belt" ? Math.sin(rad) * flip : Math.cos(rad)) >= 0 ? "right" : "left"
          : (item.ring === "belt" ? -Math.cos(rad) * flip : Math.sin(rad)) >= 0 ? "below" : "above";
        if (body.tag.dataset.side !== along) body.tag.dataset.side = along;

        if (item.ring !== "belt") {
          const degrees = trailDegrees(worked(body.data, now) / 60000);
          body.trail.setAttribute("d", arc(item.home, body.angle - degrees, body.angle - 4));
          body.trail.setAttribute("class", `trail ${body.data.status}${body.el.classList.contains("dim") ? " dim" : ""}`);
        } else {
          body.trail.setAttribute("d", "");
        }
        if (body.data.status === "needs") {
          const from = at(body.angle, SUN + 8);
          const to = at(body.angle, body.rad - 16);
          body.tether.setAttribute("x1", from.x.toFixed(1));
          body.tether.setAttribute("y1", from.y.toFixed(1));
          body.tether.setAttribute("x2", to.x.toFixed(1));
          body.tether.setAttribute("y2", to.y.toFixed(1));
          body.tether.style.display = "";
        } else {
          body.tether.style.display = "none";
        }
      });
    }
  }

  root.TeraxOrbit = { radiusFor, ringRadii, trailDegrees, slots, arrange, gapAngle, separation, spread, short, tagFor, Orbit, OUTER, INNER, GAP, SPACE };
})(globalThis);
