// ?overlay: the window as a small card that stays over the game. ?overlay=stream: the same card for an
// OBS browser source, set up by its link, never touching the window, scaled to the source's width
const OVERLAY = new URLSearchParams(location.search).has("overlay");
const STREAM = new URLSearchParams(location.search).get("overlay") === "stream";
const PIP = `<rect x=".5" y="1.5" width="9" height="7" rx="1"/><rect x="5" y="5" width="3" height="2" fill="currentColor" stroke="none"/>`;
const DISC = `<circle cx="5" cy="5" r="4.5"/><circle cx="5" cy="5" r="1.3"/>`;
const GRIP = `<path d="M9.5 4.5l-5 5M9.5 7.5l-2 2" stroke-linecap="round"/>`;
const OV_KEY = "hashi-overlay";
// the stream card's width as laid out, and the overlay's at its first size
const OV_WIDTH = 340;
// .overlay .ov's min-width in overlay.css. past the most, the card is made bigger rather than wider
const OV_WIDTH_RANGE = [240, 900];
// .ov.side's in overlay.css, a column each for the map and what's under it
const OV_SIDE_WIDTH = 500;
// the window's size at first, as big as the card at OV_WIDTH
const OV_BOX = [340, 130];
// .ov-standing's height in overlay.css
const OV_ROW_PX = 30;
const OV_LINES_MAX = 3;
// below this the card is mostly see-through: nothing blurred behind it, a shadow under the text instead
const OV_THIN_SEE = 45;
const OV_ZOOM_RANGE = [50, 300];
const OV_ROWS_RANGE = [3, 30];
// how much bigger the leaderboard's rows can be made. past the most, the card is under its least width
const OV_BOARD_ZOOM_RANGE = [0.7, 1.4];
// the card's buttons grow with it up to here: any bigger and they cover what a big card shows
const OV_TOOLS_ZOOM = 1.2;
const OV_PLAYING = [["show", "Show"], ["fade", "Fade"], ["hide", "Hide"]];
const OV_ROWS = [[5, "5"], [8, "8"], [10, "10"], [15, "15"]];
// a play stays up front this long after it's done
const OV_FRESH_MS = 3 * 60_000;

// what a stream link can say, and what it means when it doesn't
const STREAM_DEFAULTS = { view: "now", bg: 85, art: 1, playing: "show", rows: 8, live: 1, density: 1, last: 1 };

function streamSettings() {
  const q = new URLSearchParams(location.search);
  const num = (k, lo, hi) => {
    const n = Number(q.get(k));
    return q.has(k) && Number.isFinite(n) ? Math.max(lo, Math.min(hi, n)) : STREAM_DEFAULTS[k];
  };
  return {
    view: q.get("view") === "board" ? "board" : "now",
    see: num("bg", 0, 100),
    art: num("art", 0, 1) === 1,
    playing: OV_PLAYING.some(([k]) => k === q.get("playing")) ? q.get("playing") : STREAM_DEFAULTS.playing,
    rows: Math.round(num("rows", ...OV_ROWS_RANGE)),
    live: num("live", 0, 1) === 1,
    density: num("density", 0, 1) === 1,
    last: num("last", 0, 1) === 1,
  };
}

const ov = {
  set: STREAM ? streamSettings() : { see: 100, box: null, rows: 8, boardRows: 10, boardZoom: 1, art: true, status: true, live: true, density: true, last: true, playing: "show", view: "now", ...stored(OV_KEY, {}) },
  open: false,
  holding: false,
  sent: { size: "", through: null, blur: null, open: false, grow: 0 },
  // the settings' height in the window, which it grows to while they're open
  settingsH: 0,
  // the window changing size because it was asked to, not because it was dragged
  askedAt: 0,
  // how the card is fitted to the window: its zoom, and the layout that let it be the biggest
  z: 1,
  layout: { side: false, stack: false, above: false, lines: 1 },
  fitKey: "",
  newest: undefined,
  // the last play's id while its row is opened into the full result
  lastOpen: null,
  // the play whose result shows its hands
  handsOpen: null,
  // opened by the player, the card keeps the zoom it had in the box (boxZ) and the window grows to
  // growH; 0 is the player's box. `shrinking` holds that zoom while the window eases back
  boxZ: 1,
  growH: 0,
  shrinking: false,
  // the player dragging the window's size, and the height they left a map's leaderboard at
  dragging: false,
  kept: null,
  // how tall the window can get before it's off the screen's bottom, from where the leaderboard opened
  room: Infinity,
  art: { md5: null, src: null },
  card: null,
  seen: new Map(),
  // the leaderboard rows last shown, kept up dimmed while the next map's are loading
  rows: null,
  // the selected map's density, and where the song is in a play: osu!'s and Etterna's
  density: null,
  clocks: { osu: null, ett: null },
};

// the card is drawn again on every change, so something that animates in carries when it first
// showed and picks up from there
function since(key) {
  if (!ov.seen.has(key)) ov.seen.set(key, Date.now());
  return `animation-delay: -${Date.now() - ov.seen.get(key)}ms`;
}

function overlayButton() {
  return el("button", { class: "overlay-go", title: "Overlay mode", onclick: () => windowAction("overlay/on") }, icon(PIP));
}

const ovNowView = () => OVERLAY && (!STREAM || ov.set.view === "now");
const ovWantsLive = () => ovNowView() && ov.set.live;
const ovWantsClock = () => ovNowView() && ov.set.density;

function ovSave(change = () => {}) {
  change(ov.set);
  if (!STREAM) store(OV_KEY, ov.set);
  if (ovWantsLive() !== eventsLive || ovWantsClock() !== eventsClock) listen();
  render();
}

const ovEtterna = () => etternaShown(snapshot?.reader);
const ovPlaying = () => (ovEtterna() ? snapshot.reader.etterna.screen === "play" : snapshot?.reader.state === "play");
const ovResults = () => (ovEtterna() ? snapshot.reader.etterna.screen === "results" : snapshot?.reader.state === "resultScreen");

// the selected map's background, swapped in once it's loaded so the card never shows it half drawn
function ovArt(map) {
  if (!ov.set.art || !map) return null;
  if (ov.art.md5 !== (map.md5 ?? map.chart)) {
    const md5 = map.md5 ?? map.chart;
    ov.art.md5 = md5;
    const img = new Image();
    img.onload = () => ov.art.md5 === md5 && ((ov.art.src = img.src), render());
    img.onerror = () => ov.art.md5 === md5 && ((ov.art.src = null), render());
    img.src = map.ett ? `${BRIDGE}/cover/etterna?chart=${encodeURIComponent(md5)}` : `${BRIDGE}/cover/selected?md5=${md5}`;
  }
  return ov.art.src;
}

function ovMap(map) {
  pickedMap();
  const d = picked?.data ?? picked?.last;
  const showDans = snapshot.showDans !== false;
  const dans = d && showDans ? [d.dan, d.other].filter(Boolean) : [];
  const skill = d && skillFact(d.tiles);
  const above = !STREAM && ov.layout.above;
  return el("div", { class: `ov-map${picked?.data ? "" : " stale"}${above ? " wrap" : ""}`, style: above && `--lines: ${ov.layout.lines}` },
    el("div", { class: "what" },
      el("span", { class: "title" }, map.title ?? "Unknown"),
      el("span", { class: "by" }, [map.artist, diffName(map.keys, map.version)].filter(Boolean).join(" · ")),
      skill),
    el("div", { class: "numbers" },
      // a map with no MSD (one that couldn't be rated) shows none, as the window does
      (!d || d.msd != null) && el("span", { class: "msd" },
        !d ? el("b", { class: "wait" }) : el("b", {}, d.msd.toFixed(2)),
        el("small", {}, `${ratingName(map.keys, d?.msdLn)}${typeof d?.rate === "number" && d.rate !== 1 ? ` ${d.rate}x` : ""}`)),
      dans.length > 0 && el("span", { class: "dans" }, danBadges(dans, d.keys))));
}

const ovFresh = (p) => p && (playStatus(p).kind === "spin" || Date.now() - new Date(p.capturedAt) < OV_FRESH_MS);

// the play just passed, up front: how it went, then where it landed once Mania Tracker has it
function ovResult(p, map, opened = false) {
  const status = playStatus(p);
  const acc = playAcc(p.play);
  const mods = modList(p.play.mods);
  const r = p.rating;
  const elsewhere = !map || map.md5 !== p.md5;
  // by hand and column for the play they were opened on, so the next play's result starts closed
  const hands = !STREAM && !!p.live && ov.set.live && ov.handsOpen === p.id;
  const close = (e) => {
    if (e.target.closest("button")) return;
    ov.lastOpen = null;
    render();
  };
  return el("div", { class: `ov-result ${status.kind}${opened ? " opened" : ""}`, style: since(`result ${p.id}`), onclick: opened && close },
    el("div", { class: "line" },
      el("span", { class: "label" }, opened ? "Last" : "Just played"),
      stamp(status, p.id)),
    elsewhere && el("span", { class: "title", title: `${p.play.artist ?? ""} - ${chartName(p.play)}` }, chartName(p.play)),
    el("div", { class: "how" },
      acc && el("b", { class: "acc" }, acc),
      mods.length > 0 && el("span", { class: "mods" }, mods.map((m) => modBadge(m, { rate: p.play.rate }))),
      // by hand and column only when asked for; on stream nobody clicks, so it shows as set
      p.live && ov.set.live && !STREAM && el("button", {
        class: `link hands-more${hands ? " on" : ""}`,
        "aria-expanded": String(hands),
        onclick: () => {
          ov.handsOpen = hands ? null : p.id;
          // opened again, it eases in again
          ov.seen.delete(`hands ${p.id}`);
          render();
        },
      }, "Hands")),
    (p.rank || typeof r?.msd === "number" || r?.dan) && el("div", { class: "where", style: since(`where ${p.id}`) },
      p.rank && el("span", { class: `rank${p.rank.best ? " best" : ""}`, title: p.rank.best ? "A new best on this map" : "Not a new best" },
        `#${p.rank.position}`, p.rank.total && el("small", {}, ` of ${p.rank.total}`)),
      typeof r?.msd === "number" && el("span", { class: "msd" }, el("b", {}, r.msd.toFixed(2)), ` ${ratingName(p.play.keys)}`),
      r?.dan && snapshot.showDans !== false && danText(r.dan)),
    p.live && ov.set.live && STREAM && ovLive(p.live),
    hands && ovLive(p.live, since(`hands ${p.id}`)),
    ["fail", "wait"].includes(status.kind) && status.detail && el("p", { class: "why" }, status.detail));
}

function ovLast(p) {
  const status = playStatus(p);
  const acc = playAcc(p.play);
  const mods = modList(p.play.mods);
  const open = () => {
    ov.lastOpen = p.id;
    render();
  };
  return el("div", { class: `ov-last${STREAM ? "" : " opens"}`, title: STREAM ? undefined : "Show this play", onclick: !STREAM && open },
    el("span", { class: "label" }, "Last"),
    el("span", { class: "title", title: `${p.play.artist ?? ""} - ${chartName(p.play)}` }, p.play.title ?? "Unknown"),
    mods.length > 0 && el("span", { class: "mods" }, mods.map((m) => modBadge(m, { rate: p.play.rate }))),
    acc && el("b", {}, acc),
    // whether it was sent is the player's business, not the stream's
    !STREAM && el("span", { class: `dot ${status.kind}`, title: status.label }));
}

const FINGER_SHORT = { thumb: "th", index: "ix", middle: "md", ring: "rg", pinky: "pk" };

// `opening`: the result's own hands, eased in from when they were opened
function ovLive(live, opening = null) {
  const hand = (side, title) => el("span", { class: "hand" },
    el("span", { class: "label" }, title),
    el("b", {}, live.hands[side] == null ? "–" : `${accText(live.hands[side])}%`));
  const column = (c, i) => el("span", { class: `col${c.acc == null ? " none" : ""}`, title: `Column ${i + 1}, ${c.hand} ${c.finger}${c.misses ? `, ${c.misses} ${c.misses === 1 ? "miss" : "misses"}` : ""}` },
    el("b", {}, c.acc == null ? "–" : accText(c.acc, 1)),
    // full from 90% up
    el("i", { style: `--fill: ${c.acc == null ? 0 : Math.max(0, Math.min(1, (c.acc - 90) / 10))}` }),
    el("small", {}, FINGER_SHORT[c.finger] ?? ""));
  const groups = [];
  live.columns.forEach((c, i) => {
    if (!groups.length || groups.at(-1)[0].c.hand !== c.hand) groups.push([]);
    groups.at(-1).push({ c, i });
  });
  return el("div", { class: `ov-live${opening ? " hands-in" : ""}`, style: opening },
    el("div", { class: "hands" }, hand("left", "Left hand"), hand("right", "Right hand")),
    el("div", { class: "cols" }, groups.map((g) => el("span", { class: "group", style: `flex: ${g.length}` }, g.map(({ c, i }) => column(c, i))))));
}

// the map's density along it, as Mania Tracker draws it under a preview. kept from one draw to the
// next, so in a play the part played so far fills in between them
function ovDensity() {
  const d = picked?.data?.density;
  if (!ov.set.density || !d?.values?.length) return null;
  if (ov.density?.key !== picked.key) ov.density = { key: picked.key, d, node: ovDensityNode(d.values), last: null, frame: 0 };
  ovProgress();
  return ov.density.node;
}

function ovDensityNode(values) {
  const [w, h] = [1000, 100];
  const n = values.length;
  const pts = values.map((v, i) => [(i * w) / (n - 1 || 1), h - Math.max(0, Math.min(1, v)) * h]);
  const at = ([x, y]) => `${x.toFixed(1)} ${y.toFixed(1)}`;
  let curve = "";
  for (let i = 0; i < n - 1; i++) curve += ` Q ${at(pts[i])} ${at([(pts[i][0] + pts[i + 1][0]) / 2, (pts[i][1] + pts[i + 1][1]) / 2])}`;
  const edge = `M ${at(pts[0])}${curve} L ${at(pts[n - 1])}`;
  const area = `M 0 ${h} L ${at(pts[0])}${curve} L ${at(pts[n - 1])} L ${w} ${h} Z`;
  const layer = (cls) => svg("svg", { class: cls, viewBox: `0 0 ${w} ${h}`, preserveAspectRatio: "none", "aria-hidden": "true" },
    svg("defs", {}, svg("linearGradient", { id: `ov-density-${cls}`, x1: 0, y1: 0, x2: 0, y2: 1 },
      svg("stop", { offset: "0%", "stop-color": "currentColor", "stop-opacity": 0.4 }),
      svg("stop", { offset: "100%", "stop-color": "currentColor", "stop-opacity": 0.1 }))),
    svg("path", { class: "area", d: area, fill: `url(#ov-density-${cls})` }),
    svg("path", { class: "edge", d: edge, "vector-effect": "non-scaling-stroke" }));
  return el("div", { class: "ov-density" }, layer("all"), layer("done"), layer("head"), el("span", { class: "left", title: "Time left" }));
}

// { etterna, clock: { time, readAt, paused, rate } }, the clock null outside a play
function ovClock({ etterna, clock }) {
  ov.clocks[etterna ? "ett" : "osu"] = clock;
  ovProgress();
}

// how far into the map the song is, carried on from its last reading at the play's rate. it stays
// where it ended on the results
function ovProgress() {
  const dn = ov.density;
  if (!dn || !snapshot) return;
  const c = ov.clocks[ovEtterna() ? "ett" : "osu"];
  let p = null;
  // to the last note, in the time it takes at the play's rate
  let left = "";
  const going = !!c && ovPlaying();
  if (going) {
    const time = c.paused ? c.time : c.time + Math.min(Math.max(0, Date.now() - c.readAt), 1000) * c.rate;
    p = dn.last = Math.max(0, Math.min(1, (time - dn.d.from) / (dn.d.to - dn.d.from)));
    const s = Math.ceil(Math.max(0, dn.d.to - time) / (c.rate || 1) / 1000);
    left = `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  } else if (ovResults() && dn.last != null) p = dn.last;
  else dn.last = null;
  const label = dn.node.lastChild;
  if (label.textContent !== left) label.textContent = left;
  dn.node.classList.toggle("going", p != null);
  dn.node.style.setProperty("--p", p ?? 1);
  if (going && !c.paused && !dn.frame) dn.frame = requestAnimationFrame(() => {
    dn.frame = 0;
    if (ov.density === dn) ovProgress();
  });
}

function ovNow(map) {
  const last = snapshot.plays[0];
  const playing = ovPlaying();
  const fresh = !playing && ovFresh(last);
  const ett = ovEtterna();
  // the hands stay until the play's results close, the last play comes after
  const live = (playing || ovResults()) && ov.set.live && (ett ? snapshot.reader.etterna.live : snapshot.reader.live);
  const empty = ett ? "Pick a chart in Etterna to see it here." : snapshot.reader.osu ? "Select a mania map in osu! to see it here." : "Open osu! to see your map here.";
  const opened = last && !playing && !STREAM && ov.lastOpen === last.id;
  const result = !live && ov.set.last && (fresh || opened);
  const head = map ? ovMap(map) : !STREAM && el("p", { class: "ov-empty" }, empty);
  // under a whole result it'd read as that play's, so it stays with the map it's of
  const density = map && ovDensity();
  if (density) density.classList.toggle("between", !!result);
  return [
    head,
    result && density,
    live ? ovLive(live) : result ? ovResult(last, map, !fresh) : ov.set.last && last && !playing && ovLast(last),
    !result && density,
  ];
}

// on stream nobody clicks, so a row there never opens
function ovStanding(e, mine, still = false) {
  const [grade, tone] = GRADES[e.grade] ?? [e.grade, "d"];
  const open = !still && !STREAM && board.open === boardRowKey(e);
  return [el("li", { class: `ov-standing${e.username === snapshot.connection.username ? " me" : ""}${mine ? " mine" : ""}${open ? " open" : ""}`, onclick: !still && !STREAM && ((ev) => toggleBoardRow(e, ev)) },
    el("span", { class: "pos" }, `#${e.position ?? "?"}`),
    grade && el("span", { class: `grade ${tone}` }, grade),
    lookFace("avatar", e.avatarUrl && rowImg(`avatar ${e.userId ?? e.username}`, { src: e.avatarUrl, alt: "" }), rowLook(e)?.frame, 20, { key: `ov row ${e.userId}` }),
    el("span", { class: "player", style: e.avatarAccent && `--name: ${e.avatarAccent}` }, styledName(e.username, rowLook(e)?.name)),
    el("span", { class: "mods" }, e.mods.filter((m) => m !== "CL").map((m) => modBadge(m, { rate: e.rate }))),
    el("span", { class: "acc" }, typeof e.accuracy === "number" ? `${accText(e.accuracy)}%` : "")),
  open && el("li", { class: "ov-standing-detail" }, scoreDetail(e))];
}

function ovBoard(map) {
  const body = (node) => {
    node.classList.add("ov-board-body");
    node.style.setProperty("--rows", ov.set.rows);
    return node;
  };
  if (!map) return body(el("p", { class: "ov-empty" }, ovEtterna() ? "Pick a chart in Etterna to see its leaderboard." : "Select a mania map in osu! to see its leaderboard."));
  if (map.ett) return body(el("p", { class: "ov-empty" }, "Mania Tracker has no leaderboards for Etterna charts."));
  if (!board || boardKey(board) !== boardKey(map)) setBoard(map, true);
  else boardChanged();
  const { data } = board;
  const head = el("div", { class: "ov-board-head" },
    el("span", { class: "title" }, map.title ?? "Unknown"),
    boardMods(board).length > 0 && el("span", { class: "mods", title: "Only plays with these mods" }, boardMods(board).map((m) => modBadge(m))),
    data?.entries?.length > 0 && el("span", { class: "count" }, `${data.total} ${data.total === 1 ? "player" : "players"}`));
  let list;
  if (board.error) list = el("p", { class: "ov-empty" }, board.error);
  // the last board's rows, dimmed, until this one's come: the card keeps its height from map to map
  else if (!data) list = ov.rows ? el("ol", { class: "ov-standings stale", "aria-label": "Loading" }, ov.rows.map((e) => ovStanding(e.e, e.mine, true)))
    : el("ol", { class: "ov-standings", "aria-label": "Loading" }, Array.from({ length: ov.set.rows }, () => el("li", { class: "ov-standing" })));
  else if (data.unsupported || data.unknown) list = el("p", { class: "ov-empty" }, "Mania Tracker has no leaderboard for this map.");
  else if (!data.entries.length) list = el("p", { class: "ov-empty" }, nobodyPlayed(board));
  else {
    const mine = data.entries.findIndex((e) => e.username === snapshot.connection.username);
    const room = Math.max(1, ov.set.rows - (data.self && mine < 0 ? 1 : 0));
    const last = Math.max(0, data.entries.length - room);
    board.from = Math.max(0, Math.min(board.from, last));
    // a row per row's height of wheel, so a trackpad's small steps add up
    const wheel = (e) => {
      e.preventDefault();
      if (!e.deltaY) return;
      if (Math.sign(e.deltaY) !== Math.sign(board.wheel)) board.wheel = 0;
      board.wheel += e.deltaY;
      const rows = Math.trunc(board.wheel / OV_ROW_PX);
      board.wheel -= rows * OV_ROW_PX;
      const to = Math.max(0, Math.min(board.from + rows, last));
      if (to === board.from) return;
      board.from = to;
      render();
    };
    ov.rows = [...data.entries.slice(board.from, board.from + room).map((e) => ({ e })), ...(data.self && mine < 0 ? [{ e: data.self, mine: true }] : [])];
    list = el("ol", { class: "ov-standings", onwheel: wheel }, ov.rows.map((r) => ovStanding(r.e, r.mine)));
  }
  return [head, body(list)];
}

function ovSettings() {
  const s = ov.set;
  const row = (title, control) => el("div", { class: "ov-setting" }, el("span", {}, title), control);
  const see = el("input", {
    type: "range", class: "skin-seek-bar", min: 0, max: 100, step: 5, value: s.see, "aria-label": "Background",
    style: `--at: ${s.see}%`,
    onpointerdown: () => (ov.holding = true),
    oninput: (e) => {
      s.see = Number(e.target.value);
      e.target.style.setProperty("--at", `${s.see}%`);
      document.querySelector(".ov")?.style.setProperty("--see", s.see / 100);
    },
    onchange: () => ovSave(),
  });
  return el("div", { class: "ov-settings" },
    row("Background", see),
    row("Status line", switchButton(s.status, "Status line", () => ovSave((x) => (x.status = !x.status)))),
    row("Map art", switchButton(s.art, "Map art", () => ovSave((x) => (x.art = !x.art)))),
    row("While playing", segs(OV_PLAYING, s.playing, (p) => ovSave((x) => (x.playing = p)), "While playing")),
    row("Live accuracy", switchButton(s.live, "Live accuracy", () => ovSave((x) => (x.live = !x.live)))),
    row("Map density", switchButton(s.density, "Map density", () => ovSave((x) => (x.density = !x.density)))),
    row("Last play", switchButton(s.last, "Last play", () => ovSave((x) => (x.last = !x.last)))),
    el("p", { class: "ov-hint" }, "Drag its edges or corner to resize it."),
    // the overlay never takes focus on Windows, so osu! reading the mouse itself gets these clicks too
    /Windows/.test(navigator.userAgent) && el("p", { class: "ov-hint" }, "With High precision mouse enabled in osu!, clicks go through the overlay into the game."),
    el("button", { class: "link", onclick: () => ((ov.open = false), render()) }, "Done"));
}

function ovBar() {
  const account = !!snapshot.connection.username;
  const tab = (view, title, art) => el("button", {
    class: ov.set.view === view && !ov.open ? "on" : "",
    title,
    "aria-pressed": String(ov.set.view === view && !ov.open),
    onclick: () => ((ov.open = false), ovSave((x) => (x.view = view))),
  }, icon(art));
  return el("div", { class: "bar" },
    now(),
    el("div", { class: "tools" },
      account && tab("now", "Map and plays", DISC),
      account && tab("board", "Leaderboard", PODIUM),
      el("button", { class: ov.open ? "on" : "", title: "Overlay settings", "aria-pressed": String(ov.open), onclick: () => ((ov.open = !ov.open), render()) }, icon(GEAR)),
      snapshot.tray && el("button", { title: "Hide to tray", onclick: () => windowAction("hide") }, icon(TRAY)),
      el("button", { title: "Back to the window", onclick: () => windowAction("overlay/off") }, icon(MAXIMIZE))));
}

// kept, not drawn again, so it can fade as a map starts and flash when a play comes in
function ovShell() {
  if (ov.card) return ov.card;
  ov.card = el("div", {
    class: "ov",
    // the card moves it, as a title bar would, except its leaderboard rows, which open
    onmousedown: (e) => {
      if (STREAM || e.button !== 0 || e.target.closest("button, a, input, .ov-standing, .ov-standing-detail, .ov-last.opens, .ov-result.opened")) return;
      windowAction("drag");
    },
  });
  return ov.card;
}

function overlayCard() {
  const card = ovShell();
  if (!snapshot) {
    card.className = "ov";
    card.replaceChildren(el("p", { class: "status warn" }, helperDown ? "Lost Hashi's helper. Reconnecting." : ""));
    return card;
  }
  const map = shownMap();
  const newest = snapshot.plays[0]?.id;
  const flash = ov.newest !== undefined && newest && newest !== ov.newest;
  ov.newest = newest ?? null;
  const art = ovArt(map);
  const view = ov.open ? "settings" : ov.set.view === "board" && snapshot.connection.username ? "board" : "now";
  const playing = ovPlaying();
  // on stream, nothing at all rather than a card saying there's nothing
  const empty = STREAM && (view === "board" ? !map : !map && !(ov.set.last && ovFresh(snapshot.plays[0]) && !playing));
  card.className = `ov view-${view}${!STREAM && view === "now" && ov.layout.side ? " side" : ""}${!STREAM && view === "now" && ov.layout.stack ? " stack" : ""}${playing ? ` playing ${ov.set.playing}` : ""}${ov.set.see < OV_THIN_SEE ? " thin" : ""}${empty ? " empty" : ""}${ov.set.status || ov.open ? "" : " quiet"}${card.classList.contains("flash") ? " flash" : ""}`;
  card.style.setProperty("--see", ov.set.see / 100);
  if (art) card.style.setProperty("--art", `url("${art}")`);
  else card.style.removeProperty("--art");
  if (flash) {
    card.classList.remove("flash");
    void card.offsetWidth;
    card.classList.add("flash");
  }
  const parts = [
    art && el("div", { class: "ov-art" }),
    // on stream it's for the viewers: none of the controls or the notes meant for the player
    !STREAM && [ovBar(), readHint(), statusLine(snapshot.connection)],
    view === "settings" ? ovSettings() : view === "board" ? ovBoard(map) : ovNow(map),
    !STREAM && el("button", {
      class: "grip",
      title: "Resize",
      "aria-label": "Resize",
      onmousedown: (e) => e.button === 0 && windowAction("resize"),
    }, icon(GRIP))];
  card.replaceChildren(...parts.flat(Infinity).filter((c) => c != null && c !== false));
  return card;
}

function ovZoom() {
  return STREAM ? innerWidth / OV_WIDTH : ov.z;
}

// a height on the card as laid out, before its zoom. engines differ on whether they report sizes
// zoomed, so it goes by the card's width, which is the window's over the zoom laid out
function ovUnzoomed(card, px) {
  return (px * innerWidth) / ovZoom() / card.getBoundingClientRect().width;
}

const ovZoomIn = (z) => Math.max(OV_ZOOM_RANGE[0] / 100, Math.min(OV_ZOOM_RANGE[1] / 100, z));

function ovSetZoom(card, z) {
  ov.z = z;
  card.style.zoom = z;
}

// the card at one layout, as big as it fits the window, and whether the map's name and the line under it show whole
function ovTry(card, layout) {
  card.classList.toggle("side", layout.side);
  card.classList.toggle("stack", layout.stack);
  const map = card.querySelector(".ov-map");
  const title = map?.querySelector(".title");
  const lines = (n) => {
    map?.classList.toggle("wrap", layout.above);
    map?.style.setProperty("--lines", n);
  };
  lines(layout.above ? OV_LINES_MAX : 1);
  const [lo, hi] = layout.side ? [OV_SIDE_WIDTH, OV_WIDTH_RANGE[1] * 1.5] : OV_WIDTH_RANGE;
  let z = ov.z;
  // its height changes with the width the zoom leaves it, and the name's lines with that width, so
  // both are worked out until they hold. it ends on a zoom for the lines it shows, or a name that
  // wrapped last would overflow the window
  const tried = [];
  for (let i = 0; i < 4; i++) {
    // above the numbers it takes as many lines as it needs, and no more
    if (i > 0 && layout.above && title) lines(Math.max(1, Math.min(OV_LINES_MAX, Math.round(title.scrollHeight / 20))));
    const h = ovUnzoomed(card, card.getBoundingClientRect().height);
    if (!(h > 0)) break;
    z = ovZoomIn(Math.max(innerWidth / hi, Math.min(innerWidth / lo, innerHeight / h)));
    tried.push(z);
    ovSetZoom(card, z);
  }
  // a line that wraps at one size and not the next makes it go back and forth between two sizes,
  // and the bigger one overflows: it settles on the smaller, where it all fits, whichever it ended on
  const h = ovUnzoomed(card, card.getBoundingClientRect().height);
  if (h * z > innerHeight + 1 && tried.length > 1) {
    z = Math.min(...tried.slice(-2));
    ovSetZoom(card, z);
  }
  const by = map?.querySelector(".by");
  const whole = (!title || (title.scrollWidth <= title.clientWidth + 1 && title.scrollHeight <= title.clientHeight + 1)) && (!by || by.scrollWidth <= by.clientWidth + 1);
  return { z, whole, lines: Number(map?.style.getPropertyValue("--lines")) || 1 };
}

// what's playing fills the window: of the ways it can be laid out, the one it's biggest in with the
// map's name and artist whole. each hand over its columns for a tall one
function ovFitNow(card) {
  const live = card.querySelector(".ov-live");
  let best = null;
  for (const stack of live ? [false, true] : [false]) {
    for (const above of [false, true]) {
      const got = ovTry(card, { side: false, stack, above });
      const better = !best || (got.whole !== best.got.whole ? got.whole : got.z > best.got.z + 0.001);
      if (better) best = { layout: { side: false, stack, above }, got };
    }
  }
  const got = ovTry(card, best.layout);
  ov.layout = { side: best.layout.side, stack: best.layout.stack, lines: best.layout.above ? got.lines : 1, above: best.layout.above };
}

// how many rows the leaderboard has to show, null until it's loaded
function ovBoardRows() {
  const { data, error } = board ?? {};
  if (!data) return error ? 0 : null;
  const own = data.self && !data.entries.some((e) => e.username === snapshot.connection.username);
  return (data.entries?.length ?? 0) + (own ? 1 : 0);
}

// the leaderboard is as big as the window is wide, which grows down for the rows there are, up to
// boardRows. while it loads the window stays as it is, so it only moves once
function ovFitBoard(card, box) {
  ovSetZoom(card, ovZoomIn((innerWidth / OV_WIDTH) * ov.set.boardZoom));
  const list = card.querySelector(".ov-board-body");
  if (!list) return false;
  const tall = (node) => (node ? ovUnzoomed(card, node.getBoundingClientRect().height) : 0);
  const rest = tall(card) - tall(list);
  // a row opened into its score
  const detail = tall(list.querySelector(".ov-standing-detail"));
  const [fewest, most] = OV_ROWS_RANGE;
  // a px over: a scaled screen can round the window a little under what it was asked to be
  const fits = (height, less = 0) => Math.floor(((height + 1) / ov.z - rest - less) / OV_ROW_PX);
  if (ov.dragging) ov.growH = ov.sent.grow;
  else if (card.querySelector(".ov-board-head")) {
    if (!ov.sent.grow || ov.room === Infinity) ov.room = (screen.availTop ?? 0) + screen.availHeight - screenY;
    const all = ovBoardRows();
    let need = Math.ceil((rest + Math.max(fewest, Math.min(ov.set.boardRows, all ?? 0)) * OV_ROW_PX + detail) * ov.z);
    if (ov.kept?.key === boardKey(board)) need = Math.max(ov.kept.height, detail && need);
    else if (all == null) need = Math.max(need, ov.sent.grow);
    // dragged down to the fewest rows, it stays in the box
    else if (ov.set.boardRows <= fewest && ov.set.boardZoom <= 1 && !detail) need = 0;
    need = Math.min(ov.room, need);
    if (need > box + 1) ov.growH = need;
  }
  // its rows are the ones the window is growing to, so they don't wait for it
  const easing = ov.growH !== ov.sent.grow || (!ov.dragging && Date.now() - ov.askedAt < 800);
  const height = easing ? ov.growH || box : innerHeight;
  // shorter than the fewest rows: smaller
  const short = fits(height) < fewest;
  const rows = short ? fewest : Math.max(fewest, Math.min(most, fits(height, detail)));
  if (short) ovSetZoom(card, ovZoomIn(height / (rest + rows * OV_ROW_PX)));
  if (rows === ov.set.rows) return false;
  ov.set.rows = rows;
  return true;
}

// the window is the box the player drags it to, and only a drag changes it: the card is fitted inside.
// fitting tries layouts, so it's done again only when the window or what the card shows has changed.
// true when the card has to be drawn again to take it
function ovFitBox(card) {
  const view = card.classList.contains("view-board") ? "board" : card.classList.contains("view-settings") ? "settings" : "now";
  const key = [innerWidth, innerHeight, view, card.classList.contains("playing"),
    ...Array.from(card.children, (c) => c.className.replace(/\s*\b(wrap)\b/, "")),
    card.querySelector(".ov-map")?.textContent, card.querySelector(".ov-live .cols")?.childElementCount].join("|");
  let again = false;
  const now = view === "now";
  const opened = now && !!card.querySelector(".ov-result.opened, .ov-result .ov-live");
  const box = ov.set.box?.[1] ?? innerHeight;
  if (now && !opened && ov.sent.grow) ov.shrinking = true;
  if (ov.shrinking && !ov.sent.grow && (Math.abs(innerHeight - box) < 2 || Date.now() - ov.askedAt > 1500)) ov.shrinking = false;
  ov.growH = 0;
  // pinned to the top while the window grows or shrinks under it
  const held = opened || (now && ov.shrinking);
  card.classList.toggle("grown", held);
  if (held) {
    // what the player opened takes more room at the same size, rather than everything getting smaller
    card.style.height = "";
    ovSetZoom(card, ov.boxZ);
    const need = Math.ceil(ovUnzoomed(card, card.getBoundingClientRect().height) * ov.z);
    if (opened) ov.growH = Math.min(screen.availHeight, Math.max(box, need));
    ov.fitKey = "";
  } else if (key !== ov.fitKey || view === "board") {
    card.style.height = "";
    if (view === "now") {
      ovFitNow(card);
      ov.boxZ = ov.z;
    } else if (view === "board") again = ovFitBoard(card, box);
    else {
      ovSetZoom(card, ovZoomIn(innerWidth / OV_WIDTH));
      ov.settingsH = Math.ceil(ovUnzoomed(card, card.getBoundingClientRect().height) * ov.z);
    }
    ov.fitKey = again ? "" : key;
    if (view === "board") card.classList.toggle("grown", ov.growH > 0);
  }
  card.style.zoom = ov.z;
  card.style.height = `${innerHeight / ov.z}px`;
  return again;
}

function ovWindow() {
  const s = ov.set;
  if (!s.box) s.box = OV_BOX;
  if (!ov.sent.size) {
    ov.sent.size = `${s.box[0]}x${s.box[1]}x${Math.round(ov.z * 100)}`;
    ov.askedAt = Date.now();
    windowAction(`overlay-size/${ov.sent.size}`);
  }
  // the settings take the room they need while they're open, then it's the player's box again
  if (ov.open !== ov.sent.open && ov.settingsH) {
    ov.sent.open = ov.open;
    // the box again once they close, and grown again from there if it was
    ov.sent.grow = 0;
    ov.askedAt = Date.now();
    windowAction(`overlay-ease/${s.box[0]}x${ov.open ? ov.settingsH : s.box[1]}`);
  }
  // so does what the player opens on the card, at the size the card had
  if (!ov.open && !ov.sent.open && ov.growH !== ov.sent.grow) {
    ov.sent.grow = ov.growH;
    ov.askedAt = Date.now();
    windowAction(`overlay-ease/${s.box[0]}x${ov.growH || s.box[1]}`);
  }
  const blur = s.see >= OV_THIN_SEE;
  if (blur !== ov.sent.blur) {
    ov.sent.blur = blur;
    windowAction(`overlay-blur/${blur ? "on" : "off"}`);
  }
  // mania takes no clicks, so the card can still be moved off a column mid-play. only a hidden one
  // lets them through, or it'd catch clicks meant for the pause menu under it
  const through = ovPlaying() && ov.set.playing === "hide";
  if (through !== ov.sent.through) {
    ov.sent.through = through;
    windowAction(`overlay-through/${through ? "on" : "off"}`);
  }
}

// when the card changes shape, as a play starts or ends, what it keeps glides to where it goes now,
// what's new fades in and what's gone fades out where it was
const OV_GLIDE = [".bar", ".ov-map .title", ".ov-map .by", ".ov-map .skill", ".ov-map .msd", ".ov-map .dans"];
const OV_GLIDE_MS = 280;
const OV_GLIDE_EASE = "cubic-bezier(0.2, 0.8, 0.2, 1)";
const ovStill = matchMedia("(prefers-reduced-motion: reduce)");

// the card's parts in screen px, whichever way the engine reports sizes under a zoom
function ovScreen(card) {
  const k = innerWidth / card.getBoundingClientRect().width;
  return (node) => {
    const r = node.getBoundingClientRect();
    return { x: r.left * k, y: r.top * k, w: r.width * k, h: r.height * k };
  };
}

const ovSections = (card) => Array.from(card.children).filter((c) => !c.classList.contains("ov-ghost"));
const ovFind = (card, sel) => Array.from(card.querySelectorAll(sel)).find((n) => !n.closest(".ov-ghost"));

function ovShape(card) {
  return [card.className.replace(/\s*\bflash\b/, ""), ...ovSections(card).map((c) => c.classList[0])].join("|");
}

function ovBefore(card) {
  if (!card?.isConnected) return null;
  const at = ovScreen(card);
  const parts = new Map();
  for (const sel of OV_GLIDE) {
    const n = ovFind(card, sel);
    if (n) parts.set(sel, at(n));
  }
  const sections = new Map(ovSections(card).map((c) => [c.classList[0], { node: c, at: at(c) }]));
  return { shape: ovShape(card), z: ovZoom(), parts, sections };
}

function ovMotion(card, before) {
  const shape = ovShape(card);
  const now = performance.now();
  if (before && shape !== before.shape && !ovStill.matches && card.classList.contains("view-now") && before.shape.includes("view-now")) {
    const kept = new Set(ovSections(card).map((c) => c.classList[0]));
    const g = {
      start: now,
      parts: before.parts,
      fresh: [...kept].filter((k) => !before.sections.has(k)),
      gone: [...before.sections].filter(([k]) => !kept.has(k)).map(([, v]) => ({ ...v, z: before.z })),
    };
    ov.glide = g;
    // nothing may draw the card again before it's done, so what faded out goes on its own
    setTimeout(() => ov.glide === g && ((ov.glide = null), g.gone.forEach((x) => x.node.remove())), OV_GLIDE_MS);
  }
  const g = ov.glide;
  if (!g) return;
  const t = now - g.start;
  if (t >= OV_GLIDE_MS) {
    ov.glide = null;
    g.gone.forEach((x) => x.node.remove());
    return;
  }
  // a redraw midway makes the parts again, so they pick up the glide where it is
  const play = (node, frames) => (node.animate(frames, { duration: OV_GLIDE_MS, easing: OV_GLIDE_EASE, fill: "forwards" }).currentTime = t);
  const at = ovScreen(card);
  const z = ovZoom();
  for (const [sel, a] of g.parts) {
    const n = ovFind(card, sel);
    const b = n && at(n);
    if (!b?.h) continue;
    play(n, [{ transformOrigin: "0 0", transform: `translate(${(a.x - b.x) / z}px, ${(a.y - b.y) / z}px) scale(${a.h / b.h})` }, { transformOrigin: "0 0", transform: "none" }]);
  }
  for (const k of g.fresh) {
    const n = ovSections(card).find((c) => c.classList[0] === k);
    // up to the opacity it has by itself, which the art's isn't 1: the glide stays on it once done
    if (n) play(n, [{ opacity: 0, offset: 0 }]);
  }
  for (const { node, at: a, z: was } of g.gone) {
    node.classList.add("ov-ghost");
    node.style.cssText = `position: absolute; left: 0; top: 0; margin: 0; width: ${a.w / was}px; transform-origin: 0 0; pointer-events: none`;
    card.append(node);
    const b = at(node);
    node.style.transform = `translate(${(a.x - b.x) / z}px, ${(a.y - b.y) / z}px) scale(${was / z})`;
    node.getAnimations().forEach((x) => x.cancel());
    play(node, [{ opacity: 0, offset: 1 }]);
  }
}

function drawOverlay() {
  document.documentElement.classList.add("alone", "overlay");
  if (STREAM) document.documentElement.classList.add("overlay-stream");
  // a redraw mid-drag would drop the slider under the pointer
  if (ov.holding) return;
  const before = ovBefore(ov.card);
  artZoom = ovZoom();
  let card = overlayCard();
  if (app.firstChild !== card) app.replaceChildren(card);
  card.style.zoom = ovZoom();
  if (!STREAM) {
    if (ovFitBox(card)) {
      card = overlayCard();
      ovFitBox(card);
    }
    ovWindow();
    card.style.setProperty("--tools-zoom", Math.min(1, OV_TOOLS_ZOOM / ov.z));
  }
  ovMotion(card, before);
}

if (STREAM) addEventListener("resize", () => render());

if (OVERLAY && !STREAM) addEventListener("pointerup", () => ov.holding && ((ov.holding = false), render()));

if (OVERLAY && !STREAM) {
  // the card follows the window as it's dragged, any way. a size the window wasn't asked for is the
  // player's, kept once the drag stops
  let keep = 0;
  addEventListener("resize", () => {
    const onBoard = !!ov.card?.classList.contains("view-board");
    const [w, h] = ov.sent.size.split("x").map(Number);
    const same = Math.abs(innerWidth - w) < 2 && Math.abs(innerHeight - ((onBoard && ov.sent.grow) || h)) < 2;
    // the settings' own size isn't the player's, nor one grown for what they opened. the leaderboard's
    // is, as the rows it shows
    const theirs = !(Date.now() - ov.askedAt < 800 || same || ov.open || ov.sent.open || (ov.sent.grow && !onBoard) || ov.shrinking);
    if (theirs) ov.dragging = true;
    if (ov.card && !ov.holding) render();
    if (!theirs) return;
    clearTimeout(keep);
    keep = setTimeout(() => {
      ov.dragging = false;
      const grown = onBoard && innerHeight > ov.set.box[1] + 1;
      if (onBoard) {
        ov.kept = board && { key: boardKey(board), height: innerHeight };
        // a list that ends before the window does says nothing of how many rows they want
        if (ov.set.rows > ov.set.boardRows || ovBoardRows() > ov.set.rows) ov.set.boardRows = ov.set.rows;
      }
      ov.set.box = [innerWidth, grown ? ov.set.box[1] : innerHeight];
      store(OV_KEY, ov.set);
      ov.sent.size = `${ov.set.box[0]}x${ov.set.box[1]}x${Math.round(ov.z * 100)}`;
      if (grown) {
        ov.sent.grow = innerHeight;
        render();
        return;
      }
      // only so the window comes back this size: it's this size already, so nothing moves
      ov.sent.grow = 0;
      ov.askedAt = Date.now();
      windowAction(`overlay-size/${ov.sent.size}`);
    }, 300);
  });
}

// the leaderboard's rows bigger or smaller, 0 for as they were
function ovZoomBoard(by) {
  const [least, most] = OV_BOARD_ZOOM_RANGE;
  const to = by ? Math.max(least, Math.min(most, Math.round((ov.set.boardZoom + by * 0.1) * 10) / 10)) : 1;
  if (to === ov.set.boardZoom) return;
  ov.kept = null;
  ovSave((x) => (x.boardZoom = to));
}

if (OVERLAY && !STREAM) {
  const onBoard = () => !!ov.card?.classList.contains("view-board");
  addEventListener("keydown", (e) => {
    const by = { "+": 1, "=": 1, "-": -1, "_": -1, 0: 0 }[e.key];
    if (by === undefined || !(e.ctrlKey || e.metaKey) || e.altKey || !onBoard()) return;
    e.preventDefault();
    ovZoomBoard(by);
  });
  // the keys go to the game while it's in front, the wheel to what's under the pointer
  let turned = 0;
  addEventListener("wheel", (e) => {
    if (!e.ctrlKey || !onBoard()) return;
    e.preventDefault();
    e.stopPropagation();
    if (Math.sign(e.deltaY) !== Math.sign(turned)) turned = 0;
    turned += e.deltaY;
    if (Math.abs(turned) < 50) return;
    ovZoomBoard(turned < 0 ? 1 : -1);
    turned = 0;
  }, { capture: true, passive: false });
}

// fresh plays go back to the small row after a while, with nothing else changing
if (OVERLAY) setInterval(() => snapshot && !ov.holding && ovFresh(snapshot.plays[0]) && render(), 30_000);

// Settings' stream overlay: the card's link for an OBS browser source, put together from what's picked
const STREAM_KEY = "hashi-stream";
const streamPick = { ...STREAM_DEFAULTS, ...stored(STREAM_KEY, {}) };
let streamCopiedAt = 0;

function streamLink() {
  const q = new URLSearchParams({ overlay: "stream" });
  for (const [k, v] of Object.entries(streamPick)) {
    if (k in STREAM_DEFAULTS && v !== STREAM_DEFAULTS[k] && !(k === "rows" && streamPick.view !== "board")) q.set(k, v);
  }
  return `${BRIDGE}/mania-bridge/?${q}`;
}

function setStream(change) {
  change(streamPick);
  store(STREAM_KEY, streamPick);
  render();
}

async function copyStreamLink(link, input) {
  try {
    await navigator.clipboard.writeText(link);
  } catch {
    input.select();
    document.execCommand("copy");
  }
  streamCopiedAt = Date.now();
  render();
  setTimeout(render, 1600);
}

function streamSection() {
  const p = streamPick;
  const row = (title, line, control, cls = "") => el("div", { class: `setting${cls}` },
    el("div", { class: "text" }, el("span", { class: "title" }, title), line && el("span", { class: "line" }, line)),
    control);
  const link = streamLink();
  const input = el("input", { class: "stream-url", readonly: true, value: link, "aria-label": "Stream overlay link", onfocus: (e) => e.target.select() });
  return [
    el("p", { class: "group" }, "Stream overlay"),
    row("Shows", null, segs([["now", "Map and plays"], ["board", "Leaderboard"]], p.view, (v) => setStream((x) => (x.view = v)), "What it shows")),
    p.view === "board" && row("Rows", null, segs(OV_ROWS, p.rows, (v) => setStream((x) => (x.rows = v)), "Rows"), " sub"),
    row("Background", null, segs([[0, "None"], [50, "See-through"], [85, "Solid"]], p.bg, (v) => setStream((x) => (x.bg = v)), "Background")),
    row("Map art", null, switchButton(!!p.art, "Map art", () => setStream((x) => (x.art = x.art ? 0 : 1)))),
    row("While playing", null, segs(OV_PLAYING, p.playing, (v) => setStream((x) => (x.playing = v)), "While playing")),
    p.view === "now" && row("Live accuracy", "Each hand's and column's accuracy during a play.", switchButton(!!p.live, "Live accuracy", () => setStream((x) => (x.live = x.live ? 0 : 1)))),
    p.view === "now" && row("Map density", "How busy the map is along its length, filled in as it's played.", switchButton(!!p.density, "Map density", () => setStream((x) => (x.density = x.density ? 0 : 1)))),
    p.view === "now" && row("Last play", null, switchButton(!!p.last, "Last play", () => setStream((x) => (x.last = x.last ? 0 : 1)))),
    el("div", { class: "setting stream-link" },
      el("div", { class: "text" },
        el("span", { class: "title" }, "Link"),
        el("span", { class: "line" },
          "Add it in OBS as a Browser Source. Its width sets how big the card is, 400 is a good start. It keeps working while the window is in the tray. ",
          el("a", { class: "link", href: link, target: "_blank", rel: "noreferrer" }, "Preview"))),
      el("div", { class: "stream-copy" },
        input,
        el("button", { class: "key go", onclick: () => copyStreamLink(link, input) }, Date.now() - streamCopiedAt < 1500 ? "Copied" : "Copy"))),
  ];
}
