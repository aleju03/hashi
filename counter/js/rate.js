// the helper's SLOWEST and FASTEST
const RATE_MIN = 0.5;
const RATE_MAX = 2;
const RATE_STEP = 0.05;
// a note column being drawn in, for the page that changes a map
const MAP_EDIT = `<path d="M1.5 .5v9M5 .5v4"/><rect x=".5" y="6" width="2" height="1.2" rx=".4" fill="currentColor" stroke="none"/><path d="M4.4 9.5l.4-1.8 3.6-3.6 1.4 1.4-3.6 3.6z" stroke-linejoin="round"/>`;

const rateText = (r) => String(Number(r.toFixed(2)));
const rateClamp = (r) => Math.min(RATE_MAX, Math.max(RATE_MIN, Math.round(r * 100) / 100));
const rateMod = (r, keep) => (r > 1 ? (keep ? "DT" : "NC") : (keep ? "HT" : "DC"));
// what the helper adds to the difficulty's name
const rateSuffix = (r) => (r === 1 ? "" : ` ${rateText(r)}x`);
const rateName = (r, keep) => `${rateSuffix(r)}${r === 1 || keep ? "" : ` ${rateMod(r, keep)}`}`;
// the helper's SNAPS, as parts of a beat
const FLN_SNAPS = [1, 2, 3, 4, 6, 8, 12, 16];
const FLN_MS_MAX = 300;
// the helper's BREAK_BEATS
const FLN_BREAK_BEATS = 4;

function setRate(r, value) {
  if (!Number.isFinite(value)) return render();
  r.rate = rateClamp(value);
  r.makeError = null;
  r.changed?.();
  render();
}

const statText = (v) => String(Math.round(v * 10) / 10);
const odChanged = (r) => r.map && r.od !== r.map.od;
const hpChanged = (r) => r.map && r.hp !== r.map.hp;
const rateChanges = (r) => r.rate !== 1 || r.fln != null || odChanged(r) || hpChanged(r);
// what the helper adds to the difficulty's name
const changesName = (r) => `${rateName(r.rate, r.keep)}${r.fln ? " FLN" : ""}${odChanged(r) ? ` OD${statText(r.od)}` : ""}${hpChanged(r) ? ` HP${statText(r.hp)}` : ""}`;

// kept across redraws, which would throw away what's typed
function rateField(r) {
  r.field ??= el("input", {
    class: "rate-input", type: "text", inputmode: "decimal", spellcheck: "false", "aria-label": "Rate",
    onchange: () => setRate(r, Number(r.field.value.replace(",", ".").replace(/x$/i, ""))),
    onkeydown: (ev) => {
      if (ev.key !== "ArrowUp" && ev.key !== "ArrowDown") return;
      ev.preventDefault();
      setRate(r, r.rate + (ev.key === "ArrowUp" ? 0.01 : -0.01));
    },
  });
  if (!hasFocus(r.field)) r.field.value = rateText(r.rate);
  return r.field;
}

function rateStep(r, by) {
  // to the next whole step, so 1.23 goes to 1.25 and 1.2
  const steps = r.rate / RATE_STEP;
  const next = by > 0 ? Math.floor(steps + 1e-6) + 1 : Math.ceil(steps - 1e-6) - 1;
  setRate(r, next * RATE_STEP);
}

// r keeps rate, keep and field
function rateStepper(r) {
  return el("div", { class: "segs" },
    el("button", { class: "seg", disabled: r.rate <= RATE_MIN, "aria-label": "Slower", onclick: () => rateStep(r, -1) }, "−"),
    rateField(r),
    el("button", { class: "seg", disabled: r.rate >= RATE_MAX, "aria-label": "Faster", onclick: () => rateStep(r, 1) }, "+"));
}

function pitchSegs(r) {
  const up = r.rate >= 1;
  return segs([[true, up ? "DT" : "HT"], [false, up ? "NC" : "DC"]], r.keep, (keep) => {
    r.keep = keep;
    r.changed?.();
    render();
  }, up ? "DT keeps the song's pitch, NC raises it" : "HT keeps the song's pitch, DC lowers it");
}

// a number typed or stepped, kept across redraws like the rate's. `get` and `set` are the value
function numberStepper(r, key, { label, min, max, step, get, set, text = statText }) {
  const fields = (r.fields ??= {});
  const field = (fields[key] ??= el("input", {
    class: "rate-input", type: "text", inputmode: "decimal", spellcheck: "false", "aria-label": label,
    onchange: () => {
      const v = Number(field.value.replace(",", "."));
      if (Number.isFinite(v)) set(Math.min(max, Math.max(min, v)));
      render();
    },
    onkeydown: (ev) => {
      if (ev.key !== "ArrowUp" && ev.key !== "ArrowDown") return;
      ev.preventDefault();
      set(Math.min(max, Math.max(min, get() + (ev.key === "ArrowUp" ? step : -step))));
      render();
    },
  }));
  if (!hasFocus(field)) field.value = text(get());
  // to the next whole step, as the rate does
  const by = (dir) => {
    const steps = get() / step;
    const next = (dir > 0 ? Math.floor(steps + 1e-6) + 1 : Math.ceil(steps - 1e-6) - 1) * step;
    set(Math.min(max, Math.max(min, Math.round(next * 100) / 100)));
    render();
  };
  return el("div", { class: "segs" },
    el("button", { class: "seg", disabled: get() <= min, "aria-label": `Lower ${label}`, onclick: () => by(-1) }, "−"),
    field,
    el("button", { class: "seg", disabled: get() >= max, "aria-label": `Higher ${label}`, onclick: () => by(1) }, "+"));
}

function statStepper(r, key, label) {
  return numberStepper(r, key, {
    label, min: 0, max: 10, step: 0.5,
    get: () => r[key],
    set: (v) => {
      r[key] = Math.round(v * 10) / 10;
      r.made = r.makeError = null;
    },
  });
}

function flnControls(r) {
  const on = r.fln != null;
  const pick = (fln) => {
    r.fln = fln;
    r.made = r.makeError = null;
    render();
  };
  // ms starts on what a 1/4 snap is at the map's tempo
  const quarter = () => Math.min(FLN_MS_MAX, Math.round(60000 / (r.map?.bpm || 120) / 4));
  return [
    segs([[false, "Off"], [true, "On"]], on, (v) => pick(v ? { snap: 4 } : null), "Every note held until just before the next in its column"),
    on && segs([["snap", "Snap"], ["ms", "ms"]], r.fln.snap ? "snap" : "ms", (kind) => pick(kind === "snap" ? { snap: 4 } : { ms: quarter() }), "How the gap before the next note is measured"),
  ];
}

function flnGap(r) {
  if (r.fln?.snap) {
    // + is a longer gap, as it is in ms: 1/4 to 1/3
    const i = FLN_SNAPS.indexOf(r.fln.snap);
    const go = (j) => {
      r.fln = { snap: FLN_SNAPS[j] };
      r.made = null;
      render();
    };
    return el("div", { class: "segs", title: "The gap, as a part of a beat" },
      el("button", { class: "seg", disabled: i >= FLN_SNAPS.length - 1, "aria-label": "Shorter gap", onclick: () => go(i + 1) }, "−"),
      el("span", { class: "rate-input fln-snap" }, `1/${r.fln.snap}`),
      el("button", { class: "seg", disabled: i <= 0, "aria-label": "Longer gap", onclick: () => go(i - 1) }, "+"));
  }
  return numberStepper(r, "gapMs", {
    label: "Gap in ms", min: 0, max: FLN_MS_MAX, step: 5, text: (v) => String(Math.round(v)),
    get: () => r.fln.ms,
    set: (v) => {
      r.fln = { ms: Math.round(v) };
      r.made = null;
    },
  });
}

// The helper's full_ln on the page's notes ({ c, t, e } in map ms), for the preview: each held until
// the gap before the next in its column, at least half way there. A gap in ms is the game's, at the rate
function flnNotes(notes, reds, fln, rate) {
  const beatAt = (t) => {
    let beat = reds[0]?.[1] ?? 500;
    for (const [time, b] of reds) {
      if (time > t) break;
      beat = b;
    }
    return beat;
  };
  // a bar or more with nothing hit or held anywhere is a break, and nothing is held through one
  const breaks = [];
  let busy = null;
  for (const n of notes) {
    if (busy != null && n.t - busy >= FLN_BREAK_BEATS * beatAt(n.t)) breaks.push([busy, n.t]);
    busy = Math.max(busy ?? -Infinity, n.e ?? n.t);
  }
  const columns = new Map();
  for (const n of notes) {
    if (!columns.has(n.c)) columns.set(n.c, []);
    columns.get(n.c).push(n);
  }
  const out = [];
  for (const list of columns.values()) {
    list.forEach((a, i) => {
      const b = list[i + 1];
      if (!b || b.t <= a.t || breaks.some(([from, to]) => from >= a.t && to <= b.t)) return out.push(a);
      const room = b.t - a.t;
      const less = fln.snap ? beatAt(b.t) / fln.snap : fln.ms * rate;
      const end = Math.max(a.e ?? 0, Math.round(a.t + Math.max(room / 2, room - less)));
      out.push(end > a.t ? { ...a, e: end } : a);
    });
  }
  return out.sort((x, y) => x.t - y.t);
}

// osu!mania's hit windows either side of a note at an OD, widest first
const OD_WINDOWS = [["50", 151, "#8f86b8"], ["100", 127, "#5fa8ff"], ["200", 97, "#7bd389"], ["300", 64, "#ffd166"], ["MAX", 16, "#f4f1ff"]];
// stable keeps MAX at 16 ms whatever the OD, lazer narrows it from 22.4 at OD 0 through 19.4 at 5 to 13.9 at 10
function odWindow(base, od, name) {
  if (name !== "MAX") return Math.max(0, Math.floor(base - 3 * od));
  if (snapshot.reader.client !== "lazer") return base;
  return Math.floor(od <= 5 ? 22.4 - 0.6 * od : 19.4 - 1.1 * (od - 5));
}
const OD_BAR_W = 320;
const OD_BAR_H = 16;
const OD_MS_MAX = 151;

// each window as a bar out from the note's moment, the map's own outlined when the OD's changed
function odWindows(r) {
  const half = OD_BAR_W / 2;
  const x = (ms) => (ms / OD_MS_MAX) * half;
  const bars = OD_WINDOWS.map(([name, base, color]) => {
    const w = x(odWindow(base, r.od, name));
    return svg("rect", { x: half - w, y: 2, width: w * 2, height: OD_BAR_H, rx: 3, fill: color });
  });
  const own = odChanged(r) ? OD_WINDOWS.slice(0, 4).map(([name, base]) => {
    const w = x(odWindow(base, r.map.od, name));
    return svg("rect", { class: "od-own", x: half - w, y: 0.5, width: w * 2, height: OD_BAR_H + 3, rx: 4 });
  }) : [];
  return el("div", { class: "od-windows" },
    svg("svg", { viewBox: `0 0 ${OD_BAR_W} ${OD_BAR_H + 4}`, "aria-hidden": "true" }, svg("g", { class: "od-bars" }, bars), own, svg("rect", { class: "od-now", x: half - 0.75, y: 0, width: 1.5, height: OD_BAR_H + 4 })),
    el("div", { class: "od-legend" }, [...OD_WINDOWS].reverse().map(([name, base, color]) => el("span", {},
      el("i", { style: `background: ${color}` }), name, " ", el("b", {}, `±${odWindow(base, r.od, name)}`)))));
}

// 1x points straight up, an octave either way is DIAL_TURN degrees
const DIAL_W = 400;
const DIAL_H = 242;
const DIAL_X = 200;
const DIAL_Y = 164;
const DIAL_R = 130;
const DIAL_TURN = 100;
const DIAL_NAMED = [0.5, 0.75, 1, 1.5, 2];
const TORTOISE_MS = 1800;
const HARE_MS = 600;

const dialTurn = (rate) => Math.log2(rate) * DIAL_TURN;

// stronger the further from 1x, through osu!'s DT red at 1.5x and HT lime at 0.75x
const DIAL_FAST = [[0, [255, 194, 102]], [Math.log2(1.5), [255, 102, 102]], [1, [255, 51, 85]]];
const DIAL_SLOW = [[0, [226, 255, 158]], [-Math.log2(0.75), [178, 255, 102]], [1, [95, 217, 122]]];
// short pieces, each coloured for its own spot, so the fill shades from 1x out to the rate
function dialFill(turn) {
  const out = [];
  const step = 2.5 * Math.sign(turn);
  for (let a = 0; Math.abs(a) < Math.abs(turn); a += step) {
    const b = Math.abs(a + step) > Math.abs(turn) ? turn : a + step;
    out.push(svg("path", { d: dialArc(a, b, DIAL_R), stroke: dialColor(2 ** (b / DIAL_TURN)) }));
  }
  return out;
}

function dialColor(rate) {
  if (rate === 1) return "";
  const stops = rate > 1 ? DIAL_FAST : DIAL_SLOW;
  const t = Math.min(1, Math.abs(Math.log2(rate)));
  const i = t <= stops[1][0] ? 0 : 1;
  const [[a, from], [b, to]] = [stops[i], stops[i + 1]];
  const k = (t - a) / (b - a);
  return `rgb(${from.map((c, j) => Math.round(c + (to[j] - c) * k)).join(" ")})`;
}
function dialAt(turn, radius) {
  const a = turn * Math.PI / 180;
  return `${(DIAL_X + radius * Math.sin(a)).toFixed(1)} ${(DIAL_Y - radius * Math.cos(a)).toFixed(1)}`;
}
function dialArc(from, to, radius) {
  return `M${dialAt(from, radius)}A${radius} ${radius} 0 ${Math.abs(to - from) > 180 ? 1 : 0} ${to > from ? 1 : 0} ${dialAt(to, radius)}`;
}

const TORTOISE = `<g class="tortoise" transform="translate(8 206)">
  <g class="legs"><path d="M15 21v7h6v-7"/><path d="M34 21v7h6v-7"/></g>
  <path d="M10 21l-6 3"/>
  <path class="head" d="M44 19q3-8 9-7q5 1 4 6q-1 4-7 4h-6z"/>
  <path class="shell" d="M8 22q1-17 20-17t20 17z"/>
  <path d="M21 8l-3 14M35 8l3 14M13 15h30"/>
  <circle class="eye" cx="53" cy="16" r="1"/>
  <path class="ground" d="M0 30q7-2 14 0t14 0t14 0t14 0"/>
</g>`;
const HARE = `<g class="hare" transform="translate(336 206)">
  <path class="whoosh" d="M0 8h6M1 14h4M0 20h5"/>
  <g class="leap">
    <path class="coat" d="M15 18q-4 5-10 8q8 1 15-4zM34 18q5 6 13 6q-7 3-16-2z"/>
    <circle class="coat" cx="11.5" cy="13" r="3.2"/>
    <path d="M43 6q-3-9-11-10q0 8 7 12"/>
    <path class="coat" d="M12 16q1-10 14-10q10 0 14 7q1 9-10 10h-9q-9 0-9-7z"/>
    <path class="head" d="M38 12q0-7 7-7q8 1 8 6q0 5-7 5q-7 0-8-4z"/>
    <path class="head" d="M46 5q-2-9-10-11q-1 8 6 12"/>
    <circle class="eye" cx="48.5" cy="9.5" r="1"/>
  </g>
  <path class="ground" d="M0 30q7-2 14 0t14 0t14 0t14 0"/>
</g>`;
// kept across redraws so a drag keeps its needle
function rateDial(r) {
  if (!r.dial) {
    const ticks = Array.from({ length: 16 }, (_, i) => (5 + i) / 10)
      .map((x) => `M${dialAt(dialTurn(x), DIAL_R + 9)}L${dialAt(dialTurn(x), DIAL_R + (DIAL_NAMED.includes(x) ? 17 : 13))}`).join("")
      + `M${dialAt(dialTurn(0.75), DIAL_R + 9)}L${dialAt(dialTurn(0.75), DIAL_R + 17)}`;
    const names = DIAL_NAMED.map((x) => {
      const [nx, ny] = dialAt(dialTurn(x), DIAL_R + 29).split(" ");
      return `<text class="dial-name" x="${nx}" y="${Number(ny) + 4}" text-anchor="middle">${rateText(x)}x</text>`;
    }).join("");
    const node = svg("svg", { class: "rate-dial", viewBox: `0 0 ${DIAL_W} ${DIAL_H}`, role: "slider", tabindex: 0, "aria-label": "Rate", "aria-valuemin": RATE_MIN, "aria-valuemax": RATE_MAX });
    // the fill inks with the rail: on its own, a short arc's filter region (its bounds without the
    // stroke) is a couple of pixels tall and clips the stroke flat
    node.innerHTML = `<g class="dial-inked"><path class="dial-rail" d="${dialArc(-DIAL_TURN, DIAL_TURN, DIAL_R)}"/><path class="dial-ticks" d="${ticks}"/><g class="dial-fill"/></g>
      ${names}
      <g class="dial-needle"><g class="dial-hand"><path d="M${DIAL_X - 4.5} ${DIAL_Y}L${DIAL_X} ${DIAL_Y - DIAL_R + 16}L${DIAL_X + 4.5} ${DIAL_Y}z"/></g><circle cx="${DIAL_X}" cy="${DIAL_Y}" r="8.5"/></g>
      <g class="dial-doodles" style="${loop(TORTOISE_MS)}">${TORTOISE}</g>
      <g class="dial-doodles" style="${loop(HARE_MS)}">${HARE}</g>
      <text class="dial-read" x="${DIAL_X}" y="224" text-anchor="middle"><tspan class="dial-rate"/><tspan class="dial-mod" dx="8"/></text>
      <path class="dial-hit" d="${dialArc(-DIAL_TURN, DIAL_TURN, DIAL_R + 40)}L${DIAL_X} ${DIAL_Y}z"/>`;
    const q = (sel) => node.querySelector(sel);
    r.dial = { node, fill: q(".dial-fill"), hand: q(".dial-hand"), rate: q(".dial-rate"), mod: q(".dial-mod") };
    rateDialEvents(r, node);
  }
  const d = r.dial;
  const turn = dialTurn(r.rate);
  d.node.setAttribute("class", `rate-dial${r.rate > 1 ? " fast" : r.rate < 1 ? " slow" : ""}`);
  d.node.style.setProperty("--dial", dialColor(r.rate) || "var(--ink)");
  d.node.setAttribute("aria-valuenow", r.rate);
  d.node.setAttribute("aria-valuetext", `${rateText(r.rate)}x`);
  if (d.turn !== turn) d.fill.replaceChildren(...dialFill(turn));
  d.turn = turn;
  d.hand.setAttribute("transform", `rotate(${turn.toFixed(2)} ${DIAL_X} ${DIAL_Y})`);
  d.rate.textContent = `${rateText(r.rate)}x`;
  d.mod.textContent = r.rate === 1 ? "" : rateMod(r.rate, r.keep);
  return d.node;
}

function rateDialEvents(r, node) {
  const rateAt = (ev) => {
    const box = node.getBoundingClientRect();
    const k = DIAL_W / box.width;
    const turn = Math.atan2((ev.clientX - box.left) * k - DIAL_X, DIAL_Y - (ev.clientY - box.top) * k) * 180 / Math.PI;
    return 2 ** (Math.max(-DIAL_TURN, Math.min(DIAL_TURN, turn)) / DIAL_TURN);
  };
  node.querySelector(".dial-hit").addEventListener("pointerdown", (ev) => {
    if (ev.button !== 0) return;
    ev.preventDefault();
    // on the window: every step redraws the page, which would drop a capture
    const move = (e) => {
      if (!r.dial.node.isConnected || !e.buttons) return up();
      const next = rateClamp(Math.round(rateAt(e) / RATE_STEP) * RATE_STEP);
      if (next !== r.rate) setRate(r, next);
    };
    const up = () => ["pointermove", "pointerup", "pointercancel"].forEach((name) => removeEventListener(name, name === "pointermove" ? move : up));
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
    addEventListener("pointercancel", up);
    move(ev);
  });
  node.addEventListener("keydown", (ev) => {
    const by = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[ev.key];
    if (!by) return;
    ev.preventDefault();
    rateStep(r, by);
  });
}

// the map's MSD and dan at 1x and at the dial's rate, worked out here. while a new rate is worked
// out the last one stays, faded
function rateDanAt(r, rate, wait) {
  r.dans ??= new Map();
  if (r.dans.has(rate)) return r.dans.get(rate);
  if (!r.danAsked?.has(rate)) {
    (r.danAsked ??= new Set()).add(rate);
    const load = async () => {
      let data = {};
      try {
        const res = await fetch(`${BRIDGE}/dan/rate/${r.map.md5}?rate=${rate}`);
        if (res.ok) data = await res.json();
      } catch {}
      data.keys = r.map.keys;
      await drawnBadges(data);
      r.dans.set(rate, data);
      render();
    };
    if (wait) {
      // the rate passed over on the way never loads, so it's asked for again if it comes back
      clearTimeout(r.danTimer);
      if (r.danPending != null) r.danAsked.delete(r.danPending);
      r.danPending = rate;
      r.danTimer = setTimeout(() => { r.danPending = null; load(); }, 200);
    } else load();
  }
  return null;
}

function rateDanFacts(r) {
  const was = rateDanAt(r, 1, false);
  const got = rateDanAt(r, r.rate, true);
  if (got) r.danShown = got;
  const now = got ?? r.danShown;
  if (!was || !now) return null;
  const stale = !got;
  const showDans = snapshot.showDans !== false;
  const msd = (d) => (d.msd != null ? d.msd.toFixed(2) : "–");
  const badge = (d) => (d.dan ? danBadge(d.dan, d.keys) : el("span", {}, "–"));
  return [
    (was.msd != null || now.msd != null) && el("div", { class: `rate-fact${stale ? " stale" : ""}` },
      el("span", { class: "rate-fact-label" }, ratingName(now.keys ?? was.keys, now.msdLn)),
      el("span", { class: "rate-was" }, msd(was)),
      el("span", { class: "rate-arrow", "aria-hidden": "true" }, "→"),
      el("b", {}, msd(now))),
    showDans && (was.dan || now.dan) && el("div", { class: `rate-fact rate-dan${stale ? " stale" : ""}` },
      el("span", { class: "rate-fact-label" }, "Dan"),
      el("span", { class: "rate-was" }, badge(was)),
      el("span", { class: "rate-arrow", "aria-hidden": "true" }, "→"),
      el("b", {}, badge(now))),
  ];
}
