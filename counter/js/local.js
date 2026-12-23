// the plays osu! already had saved. The helper finds and sends them, so they keep going with the page
// or the whole window closed
let localPage = null;
let localJob = null;
// what was found and picked, for when the page is opened again
let localKept = null;

const LOCAL_ROWS = 8;
// of one map's plays, before they're all asked for
const LOCAL_MAP_PLAYS = 8;
// covers that fit in the box
const LOCAL_CARDS = 5;
const LOCAL_ASK_MS = 1000;
const LOCAL_TOLD = "hashi-local-told";
const LOCAL_GAMES = [["stable", "osu!stable"], ["lazer", "osu!lazer"]];
const LOCAL_LEFT = {
  name: (p) => `Played as ${p.name || "no name"}`,
  map: () => "The map isn't on this computer",
  replay: () => "Has no replay saved",
  tracked: () => "Already tracked",
  deleted: () => "You deleted it from your profile",
  convert: () => "Not a mania map",
  practice: () => "A practice map or a cut",
  refused: (p) => p.refused ?? "Mania Tracker refused it before",
  better: () => "You already sent a better one",
};
const LOCAL_LEFT_GROUPS = { name: "Other names", map: "No map", replay: "No replay", tracked: "Already tracked", deleted: "Deleted", convert: "Not a mania map", practice: "Practice and cuts", refused: "Refused before", better: "Better one sent" };
const LOCAL_RESULTS = {
  taken: "Another player already has this play",
  review: "Saved, but hidden and not counted",
  failed: "Couldn't be sent",
  already: "Already tracked",
};

const LOCAL_MARKS = { sent: "Added", already: "Already tracked", taken: "Blocked", failed: "Not sent", review: "Not counted" };

const localCount = (n) => n.toLocaleString("en-US");
const localPlays = (n) => `${localCount(n)} ${n === 1 ? "play" : "plays"}`;
// as osu! compares names: case aside, and a space is an underscore
const localName = (name) => String(name ?? "").trim().toLowerCase().replaceAll(" ", "_");
const localDate = (at) => new Date(at).toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });

const localRunning = () => !!localJob && !localJob.over;

function openLocal() {
  settingsOpen = true;
  ettPage = null;
  if (!localJob && localKept && localKept.user === snapshot.connection.username) {
    localPage = localKept;
    return render();
  }
  localPage = { user: snapshot.connection.username, step: localJob ? "send" : "start", games: null, found: {}, plays: null, mine: new Set(), picked: new Set(), q: "", open: null, whole: false, over: null, peek: null, tab: null, at: 0 };
  render();
  if (!localJob) findLocalGames();
}

// which games are here, so nothing is read until it's asked for
async function findLocalGames() {
  const p = localPage;
  const res = await fetch(`${BRIDGE}/local/games`).catch(() => null);
  const games = res?.ok ? await res.json().catch(() => null) : null;
  Object.assign(p, { games: games ?? {}, error: games ? null : "Couldn't look for osu!." });
  if (localPage === p && p.step === "start") render();
}

function closeLocal() {
  localKept = localPage && !localJob && !localPage.error && localPage.step !== "start" ? localPage : null;
  dropLocal();
  render();
}

// the results are kept until they've been seen here, also when the window closes on them
function dropLocal() {
  if (localPage && localJob?.over) {
    tellLocal("seen");
    localJob = null;
  }
  localPage = null;
}

async function scanLocal() {
  const p = localPage;
  Object.assign(p, { step: "scan", error: null, doing: null, checked: null, known: 0 });
  // cover ids only last one scan
  localCovers.clear();
  localCards.clear();
  localArt.clear();
  let looking = true;
  const watch = async () => {
    while (looking) {
      const now = await askLocal().catch(() => null);
      if (!looking) return;
      if (now?.scanning) {
        Object.assign(p, { found: now.found, doing: now.doing, checked: now.checked });
        if (localPage === p) render();
      }
      await new Promise((r) => setTimeout(r, 300));
    }
  };
  watch();
  try {
    const res = await fetch(`${BRIDGE}/local/scan`, { method: "POST" });
    if (!res.ok) throw new Error();
    const out = await res.json();
    p.found = out.found ?? {};
    p.unread = out.unread;
    // the ones the site already had last time, not looked at again
    p.known = out.known ?? 0;
    p.siteBest = out.site_best ?? {};
    p.plays = out.plays.map((x) => ({ ...x, title: x.title || "Unknown map" })).sort((a, b) => b.at - a.at);
    p.step = localNames(p).some((n) => !n.account) ? "names" : "review";
    localReady(p);
  } catch {
    // it doesn't look while some are being sent
    if (await pickUpLocal()) return;
    p.error = "Couldn't look for your plays.";
    if (localKept === p) localKept = null;
  } finally {
    looking = false;
  }
  if (localPage === p) render();
}

// the first covers, there by the time the names are gone through
function localReady(p) {
  for (const [play] of localOffer(p).maps.slice(0, LOCAL_ROWS)) localCover(play);
}

async function askLocal(query = "") {
  const res = await fetch(`${BRIDGE}/local${query}`);
  if (!res.ok) throw new Error();
  return res.json();
}

const tellLocal = (what) => fetch(`${BRIDGE}/local/${what}`, { method: "POST" }).catch(() => {});

function localNames(p) {
  const own = localName(snapshot.connection.username);
  const names = new Map();
  for (const play of p.plays) {
    const key = localName(play.name);
    const n = names.get(key) ?? { key, name: play.name, plays: [], account: key === own };
    n.plays.push(play);
    names.set(key, n);
  }
  return [...names.values()].sort((a, b) => b.account - a.account || b.plays.length - a.plays.length);
}

function localSplit(p) {
  const own = localName(snapshot.connection.username);
  const go = [];
  const left = [];
  for (const play of p.plays) {
    const name = localName(play.name);
    const why = name !== own && !p.mine.has(name) ? "name" : play.missing;
    if (why) left.push({ play, why });
    else go.push(play);
  }
  return { go, left };
}

// The best play of each map, speed and mods, by stable's accuracy and by ScoreV2's, which Dan goes by:
// often the same play. The ones the site has count too, also deleted ones, or the second best would
// go in their place
function localBest(p, go) {
  const site = new Map(Object.entries(p.siteBest));
  for (const { missing, combo, accuracies: [stable, v2] } of p.plays) {
    if (missing !== "tracked" && missing !== "deleted") continue;
    const had = site.get(combo) ?? [0, 0];
    site.set(combo, [Math.max(had[0], stable), Math.max(had[1], v2)]);
  }
  const tops = new Map();
  for (const play of go) {
    const top = tops.get(play.combo);
    if (!top) {
      tops.set(play.combo, [play, play]);
      continue;
    }
    for (const by of [0, 1]) {
      const [a, b] = [play, top[by]];
      if ((a.accuracies[by] - b.accuracies[by] || a.accuracies[1 - by] - b.accuracies[1 - by] || a.at - b.at) > 0) top[by] = play;
    }
  }
  // id → what it's the best by
  const best = new Map();
  for (const [combo, [stable, v2]] of tops) {
    const had = site.get(combo) ?? [0, 0];
    let most = had[1];
    if (stable.accuracies[0] > had[0]) {
      best.set(stable.id, "Best");
      most = Math.max(most, stable.accuracies[1]);
    }
    if (v2.accuracies[1] > most) best.set(v2.id, "Best ScoreV2");
  }
  return best;
}

// the maps with a best play to send, and what's left out: a map with only worse ones than the site has
// is there, still to be added by hand
function localOffer(p) {
  // gone through again only for other names, with tens of thousands of plays it's felt in every click
  const names = [snapshot.connection.username, ...p.mine].join("\n");
  if (p.offer?.plays === p.plays && p.offer.names === names) return p.offer;
  const { go, left } = localSplit(p);
  const best = localBest(p, go);
  const all = localMaps(go);
  const offered = (plays) => plays.some((x) => best.has(x.id));
  const maps = all.filter(offered).map((plays) => [...plays.filter((x) => best.has(x.id)), ...plays.filter((x) => !best.has(x.id))]);
  const worse = all.filter((plays) => !offered(plays)).flat().map((play) => ({ play, why: "better" }));
  return (p.offer = { plays: p.plays, names, go, best, maps, left: [...worse, ...left].sort((a, b) => b.play.at - a.play.at) });
}

let localPressed = false;
addEventListener("pointerdown", () => (localPressed = true), true);
for (const name of ["pointerup", "pointercancel", "blur"]) addEventListener(name, () => (localPressed = false), true);

function localJobOf(plays) {
  return {
    plays: new Map(plays.map((x) => [x.id, x])), results: new Map(), notes: new Map(),
    count: { sent: 0, already: 0, taken: 0, failed: 0, review: 0 }, uploaded: 0, paused: false, over: false, stopped: false,
  };
}

async function sendLocal(plays) {
  const p = localPage;
  const job = (localJob = localJobOf(plays));
  localKept = null;
  Object.assign(p, { step: "send", tab: null, at: 0 });
  scroller().scrollTop = 0;
  render();
  const res = await fetch(`${BRIDGE}/local/send`, { method: "POST", body: JSON.stringify(plays.map((x) => x.id)) }).catch(() => null);
  if (res?.ok) return followLocal(job);
  localJob = null;
  Object.assign(p, { step: "scan", plays: null, error: "Couldn't start sending them." });
  render();
}

async function followLocal(job) {
  while (localJob === job && !job.over) {
    const now = await askLocal(`?since=${job.results.size}`).catch(() => null);
    if (localJob !== job) return;
    if (now && !now.job) {
      // connected to another account, the rest aren't sent
      job.stopped = job.over = true;
    } else if (now) {
      for (const [id, result, note] of now.job.results) {
        job.results.set(id, result);
        if (note) job.notes.set(id, note);
        job.count[result]++;
      }
      const { paused, stopped, over } = now.job;
      const uploaded = now.job.uploaded ?? job.results.size;
      const changed = now.job.results.length > 0 || uploaded !== job.uploaded || paused !== job.paused || stopped !== job.stopped || over !== job.over;
      Object.assign(job, { uploaded, paused, stopped, over });
      if (!changed) {
        await new Promise((r) => setTimeout(r, LOCAL_ASK_MS));
        continue;
      }
    }
    // a redraw between the press and the release would take the button away, and the click with it
    while (localPressed) await new Promise((r) => setTimeout(r, 100));
    if (job.over) break;
    render();
    await new Promise((r) => setTimeout(r, LOCAL_ASK_MS));
  }
  if (localJob !== job) return;
  // once, though they're picked up again by every window opened before they're seen
  const told = `${job.plays.size} ${job.plays.keys().next().value}`;
  const again = stored(LOCAL_TOLD, null) === told;
  store(LOCAL_TOLD, told);
  if (localPage) localPage.tab = null;
  else if (!again) {
    const { taken } = job.count;
    toast({ kind: "local", label: "Local plays", line: localHeadline(job), sub: taken > 0 && `${localPlays(taken)} blocked` });
  }
  render();
}

// a window opened while they're being sent, or after they were
let localAsked = false;
async function resumeLocal() {
  if (localAsked || !snapshot?.localPlays) return;
  localAsked = true;
  await pickUpLocal();
}

async function pickUpLocal() {
  const now = await askLocal("?plays=1").catch(() => null);
  if (!now?.job || localJob) return false;
  localJob = localJobOf(now.job.plays);
  localKept = null;
  if (localPage) localPage.step = "send";
  followLocal(localJob);
  render();
  return true;
}

function localAgain() {
  return el("button", {
    class: "link",
    onclick: () => {
      Object.assign(localPage, { plays: null, found: {}, at: 0 });
      scanLocal();
      render();
    },
  }, "Look again");
}

// the site has them all, or all it's going to get, and is going through them
const localAllSent = (job) => !job.over && (job.stopped || job.uploaded >= job.plays.size);

function localProgress(job) {
  return localAllSent(job)
    ? { n: job.results.size, of: job.uploaded, text: "processed" }
    : { n: job.uploaded, of: job.plays.size, text: "sent" };
}

function localHeadline(job) {
  const { sent } = job.count;
  if (job.stopped) return `Stopped after ${localPlays(job.uploaded)}`;
  return sent ? `${localPlays(sent)} now on your profile` : "Nothing new went to your profile";
}

const BOX_DOODLE = `<svg viewBox="0 0 84 62" width="84" height="62" aria-hidden="true"><g class="ink">
  <path class="ground" d="M3 58q20-3 40-1t38-1"/>
  <path class="sheet" d="M24 27 20 8q9-3 17-4l4 22z"/><path class="line" d="M25 13q5-1.5 9-2M26.5 18.5q5-1.5 9-2"/>
  <path class="sheet" d="M41 27 45 5q8 .5 15 3l-5 20z"/><path class="line" d="M48.5 11.5q5 .5 7.5 1.5M47.5 17q5 .5 7 1.5"/>
  <path class="side" d="M15 26q27 2.5 54-.5-.5 16-1.5 31-26 2-51 .5-1.5-15-1.5-31z"/>
  <path class="flap" d="M15 26q-6 4-10 10 5 1.5 10.5 1.5M69 25.5q6 4 10.5 9.5-5 2-11 2"/>
  <path class="tape" d="M42 27.5q.5 5 0 9"/>
</g></svg>`;

function folderDoodle() {
  const node = el("span", { class: "local-box" });
  node.innerHTML = `<svg viewBox="0 -8 84 76" width="100" height="90" aria-hidden="true"><g class="ink">
    <path class="ground" d="M3 65q20-3 40-1t38-1"/>
    <path class="flap" d="M10 62q-1-19-.5-38.500 9-1.500 18-.5l5 6.500q21-1 41.500 0 1 16 0 32.500z"/>
    <path class="sheet" d="M42-4q20 .5 20.500 20.500Q62 37 42 37.500 22 37 21.500 16.500 22-3.500 42-4z"/>
    <path class="side" d="M10 37q32-1.500 64.500 0 .5 12.500 0 25.500-32 1-64.500 0-.5-13 0-25.500z"/>
  </g><text x="42" y="22">osu!</text></svg>`;
  return node;
}

function boxDoodle() {
  const node = el("span", { class: "local-box" });
  node.innerHTML = BOX_DOODLE;
  return node;
}

// kept across redraws so loaded covers don't fade in again
const localCovers = new Map();
// a play can be in the list and in the box, and a node only in one place
const localCards = new Map();
// by map, the ones that are loaded: another of its plays has it at once
const localArt = new Map();
const LOCAL_KEPT = 64;

// the ones used last, or paging through a big library would keep every cover
function localKeep(kept, key, value) {
  kept.delete(key);
  kept.set(key, value);
  if (kept.size > LOCAL_KEPT) kept.delete(kept.keys().next().value);
}

function localCover(play, kept = localCovers) {
  let node = kept.get(play.id);
  if (!node) {
    node = el("div", { class: "cover" });
    const show = (src) => {
      node.style.setProperty("--cover", `url("${src}")`);
      node.classList.add("loaded");
    };
    if (localArt.has(play.map)) show(localArt.get(play.map).src);
    else if (play.cover) {
      const img = new Image();
      img.onload = () => {
        localKeep(localArt, play.map, img);
        show(img.src);
      };
      // ?small: 1.3.0 had the whole background here, and the window keeps what it loaded for an hour
      img.src = `${BRIDGE}/cover/local:${play.id}?small`;
    }
  }
  localKeep(kept, play.id, node);
  return node;
}

function localRow(play, note, cls = "", act = null) {
  const diff = diffName(play.keys, play.version);
  const mods = modList(play.mods);
  return el("li", { class: `local-row ${cls}` },
    localCover(play),
    el("div", { class: "text" },
      play.map_id
        ? el("a", { class: "title", href: `https://osu.ppy.sh/b/${play.map_id}`, target: "_blank", rel: "noreferrer", title: `${play.artist} - ${play.title}\nOpen on osu!` }, play.title)
        : el("span", { class: "title", title: `${play.artist} - ${play.title}` }, play.title),
      el("div", { class: "facts" },
        diff && el("span", {}, diff),
        mods.length > 0 && el("span", { class: "mods" }, mods.map((m) => modBadge(m, { rate: play.rate }))),
        play.accuracy != null && el("span", {}, pct(play.accuracy))),
      note && el("span", { class: "reason" }, note)),
    el("div", { class: "side" }, el("span", { class: "when" }, localDate(play.at)), act));
}

// what osu! has of the play, under another account
const localScore = (id) => id && el("a", { class: "link", href: `https://osu.ppy.sh/scores/${id}`, target: "_blank", rel: "noreferrer" }, "Score on osu!");

// kept across redraws, for the caret
function localSearch(p, key = "q") {
  return (p[`${key}Field`] ??= el("input", {
    class: "board-search local-search", type: "search", spellcheck: "false", placeholder: "Search plays", "aria-label": "Search plays",
    oninput: (ev) => {
      p[key] = ev.target.value.trim().toLowerCase();
      p.at = 0;
      render();
    },
  }));
}

const localFound = (q, play) => !q || `${play.artist} ${play.title} ${play.version}`.toLowerCase().includes(q);

function localPeek(p, key) {
  Object.assign(p, { peek: key, peekQ: "", peekQField: null, at: 0 });
  render();
}

function localPeekList(p, n) {
  const rows = n.plays.filter((x) => localFound(p.peekQ, x));
  return el("div", { class: "local-peek" },
    n.plays.length > LOCAL_ROWS && localSearch(p, "peekQ"),
    rows.length ? localList(rows, (x) => localRow(x)) : el("p", { class: "caption" }, "No plays match."));
}

function localPick(p, play) {
  const on = p.picked.has(play.id);
  return el("button", {
    class: on ? "link" : "key", "aria-label": `${on ? "Take out" : "Add"} ${play.title}, ${pct(play.accuracy)}`,
    onclick: () => {
      if (!p.picked.delete(play.id)) p.picked.add(play.id);
      render();
    },
  }, on ? "Take out" : "Add");
}

// the newest play first, in the maps and in each one
function localMaps(plays) {
  const maps = new Map();
  for (const play of plays) {
    const list = maps.get(play.map);
    if (list) list.push(play);
    else maps.set(play.map, [play]);
  }
  return [...maps.values()];
}

function localMapRow(p, plays, best) {
  const [play] = plays;
  if (plays.length === 1) return localRow(play, null, p.picked.has(play.id) ? "in" : "", localPick(p, play));
  const open = p.open === play.map;
  const inside = plays.filter((x) => p.picked.has(x.id)).length;
  const shown = p.whole ? plays : plays.slice(0, LOCAL_MAP_PLAYS);
  // stable and lazer count accuracy differently
  const both = plays.some((x) => x.client !== play.client);
  const diff = diffName(play.keys, play.version);
  return el("li", { class: `local-map${open ? " open" : ""}` },
    el("button", {
      class: "local-row", "aria-expanded": String(open),
      onclick: () => {
        Object.assign(p, { open: open ? null : play.map, whole: false });
        render();
      },
    },
      localCover(play),
      el("span", { class: "text" },
        el("span", { class: "title", title: `${play.artist} - ${play.title}` }, play.title),
        diff && el("span", { class: "facts" }, el("span", {}, diff))),
      el("span", { class: "side" },
        el("b", {}, localPlays(plays.length)),
        inside > 0 && el("span", { class: "inside" }, `${localCount(inside)} in the box`)),
      inkIcon("turn", `<path d="M3 5.200 7 9.300l4.200-4.200"/>`)),
    open && el("ul", {}, shown.map((x) => {
      const mods = modList(x.mods);
      return el("li", {},
        el("b", {}, pct(x.accuracy)),
        mods.length > 0 && el("span", { class: "mods" }, mods.map((m) => modBadge(m, { rate: x.rate }))),
        el("span", { class: "when" }, localDate(x.at)),
        both && el("span", { class: "when" }, x.client),
        best.has(x.id) && el("span", { class: "best" }, best.get(x.id)),
        localPick(p, x));
    })),
    open && shown.length < plays.length && el("button", {
      class: "link local-all",
      onclick: () => {
        p.whole = true;
        render();
      },
    }, `Show all ${localCount(plays.length)}`));
}

const PICKS_DOODLE = `<svg viewBox="0 0 200 92" width="200" height="92" aria-hidden="true"><g class="ink">
  <path class="ground" d="M4 87q48-4 96-1t96-2"/><path class="side" d="M34 20q66 5 132-1-1 36-3 66-64 4-126 1-2-31-3-66z"/>
  <path class="flap" d="M34 20Q20 29 11 42q12 3 25 3M166 19q14 9 24 22-12 4-25 4"/><path class="tape" d="M100 23q1 10 0 19"/>
</g></svg>`;

// the last ones added stick out of it
function localPicks(p, picks) {
  const front = el("span", { class: "local-box" });
  front.innerHTML = PICKS_DOODLE;
  const tip = el("div", { class: "tip" });
  const over = (play) => {
    p.over = play?.id ?? null;
    tip.replaceChildren(...(play ? [
      el("b", {}, play.title),
      el("span", {}, [diffName(play.keys, play.version), pct(play.accuracy), localDate(play.at)].filter(Boolean).join(", ")),
    ] : []));
  };
  const cards = picks.slice(-LOCAL_CARDS);
  over(cards.find((x) => x.id === p.over));
  return el("div", { class: "local-picks" },
    cards.map((play) => el("button", {
      class: "local-row", "aria-label": `Take out ${play.title}, ${pct(play.accuracy)}`,
      onmouseenter: () => over(play), onmouseleave: () => over(null), onfocus: () => over(play), onblur: () => over(null),
      onclick: () => {
        p.picked.delete(play.id);
        p.over = null;
        render();
      },
    }, localCover(play, localCards))),
    front, tip);
}

function localList(rows, draw) {
  const p = localPage;
  const pages = Math.max(1, Math.ceil(rows.length / LOCAL_ROWS));
  p.at = Math.max(0, Math.min(p.at, pages - 1));
  const from = p.at * LOCAL_ROWS;
  const turn = (by) => () => {
    p.at += by;
    p.open = null;
    render();
  };
  const shown = rows.slice(from, from + LOCAL_ROWS).map(draw);
  // as tall on every page, so the buttons under it stay where they are
  return [
    el("ul", { class: `local-rows${pages > 1 ? " paged" : ""}${shown.some((x) => x.querySelector(".reason")) ? " tall" : ""}`, style: `--rows: ${LOCAL_ROWS}` }, shown),
    pages > 1 && el("div", { class: "pager" },
      el("button", { class: "link", disabled: p.at === 0, onclick: turn(-1) }, "Previous"),
      el("span", {}, `${localCount(from + 1)}–${localCount(from + shown.length)} of ${localCount(rows.length)}`),
      el("button", { class: "link", disabled: p.at === pages - 1, onclick: turn(1) }, "Next")),
  ];
}

function localTabs(tabs, current) {
  return el("div", { class: "local-tabs" }, segs(tabs.map(([key, text, n]) => [key, `${text} ${localCount(n)}`]), current, (key) => {
    localPage.tab = key;
    localPage.at = 0;
    render();
  }, "Plays"));
}

const localFact = (label, value, cls = "") => el("div", { class: `local-fact ${cls}` }, el("span", {}, label), el("b", {}, value));

// only the default folders are known until the game has been open, so one installed elsewhere isn't seen
function localUnseen(p, seen = p.found) {
  if (p.unread) return "osu!lazer's plays couldn't be read.";
  const unseen = LOCAL_GAMES.filter(([g]) => seen[g] == null).map(([, name]) => name);
  if (!unseen.length) return null;
  if (unseen.length === LOCAL_GAMES.length) return "If osu! is installed somewhere else, open it and look again.";
  return `${unseen[0]} wasn't found. If you play it, open it and look again.`;
}

function localStart(p) {
  if (!p.games) return boxDoodle();
  const games = LOCAL_GAMES.filter(([g]) => p.games[g] != null);
  const unseen = !p.error && localUnseen(p, p.games);
  return [
    el("p", { class: "say" }, p.error ?? (games.length ? `Found ${games.map(([, name]) => name).join(" and ")}` : "osu! wasn't found.")),
    games.length > 0 && el("ul", { class: "local-games" }, games.map(([g, name]) => el("li", {}, folderDoodle(), el("b", {}, name), el("span", {}, p.games[g])))),
    games.length > 0 && el("p", { class: "caption" }, "Looks through your saved replays and finds their maps. You pick what to send after."),
    unseen && el("p", { class: "caption" }, unseen),
    el("div", { class: "local-go" },
      games.length > 0 && el("button", { class: "primary", onclick: () => { scanLocal(); render(); } }, "Search for plays"),
      (p.error || unseen) && el("button", { class: games.length ? "link" : "key go", onclick: findLocalGames }, "Look again"),
      !games.length && boxDoodle()),
  ];
}

function localScanStep(p) {
  if (p.doing === "maps") return el("p", { class: "caption" }, "Finding their maps…");
  if (p.doing !== "site" || !p.checked) return null;
  const [n, of] = p.checked;
  return [
    el("div", { class: "local-bar", role: "progressbar", "aria-label": "Plays checked", "aria-valuemin": 0, "aria-valuemax": of, "aria-valuenow": n },
      el("i", { style: `width: ${of ? (100 * n) / of : 0}%` })),
    el("p", { class: "local-left" }, el("span", {}, "Checking which ones Mania Tracker has"), el("b", {}, `${localCount(n)} of ${localCount(of)}`)),
  ];
}

function localScan(p) {
  const games = LOCAL_GAMES.filter(([g]) => p.found[g] != null);
  const none = p.plays && !p.plays.length;
  const nowhere = none && !games.length;
  return [
    el("p", { class: "say" }, p.error ?? (nowhere ? "osu! wasn't found." : none ? "No saved plays found." : "Looking for your plays…")),
    none && el("p", { class: "lead" }, nowhere ? localUnseen(p) : "osu! has no mania plays saved on this computer."),
    none && !nowhere && localUnseen(p) && el("p", { class: "caption" }, localUnseen(p)),
    !none && el("div", { class: "local-facts" }, games.map(([g, name]) => localFact(name, localPlays(p.found[g])))),
    !p.error && !p.plays && localScanStep(p),
    (p.error || none) && el("button", { class: "key go local-again", onclick: () => { scanLocal(); render(); } }, "Look again"),
    boxDoodle(),
  ];
}

function localNameRow(p, n) {
  const on = n.account || p.mine.has(n.key);
  const open = p.peek === n.key;
  const first = localDate(n.plays.at(-1).at);
  const last = localDate(n.plays[0].at);
  return el("li", { class: `local-name${on ? " on" : ""}` },
    el("button", {
      class: "pick", "aria-pressed": String(on), disabled: n.account,
      onclick: () => {
        if (!p.mine.delete(n.key)) p.mine.add(n.key);
        localReady(p);
        render();
      },
    },
      inkIcon("check", TICK_GLYPH),
      el("span", { class: "text" },
        el("span", { class: "title" }, n.name || "No name"),
        el("span", { class: "line" }, n.account ? "Your account" : first === last ? first : `${first} to ${last}`)),
      el("span", { class: "count" }, localPlays(n.plays.length))),
    !n.account && el("button", {
      class: "link", "aria-expanded": String(open), "aria-label": `Plays as ${n.name || "no name"}`,
      onclick: () => localPeek(p, open ? null : n.key),
    }, open ? "Hide" : "See plays"),
    open && localPeekList(p, n));
}

// a name with a play or two is mostly someone whose replay was watched or saved here
const LOCAL_FEW_PLAYS = 2;
const LOCAL_NAME_ROWS = 4;

function localNameChip(p, n) {
  const open = p.peek === n.key;
  const ticked = p.mine.has(n.key);
  return el("button", {
    class: `local-chip${ticked ? " on" : ""}${open ? " open" : ""}`, "aria-expanded": String(open),
    "aria-label": `Plays as ${n.name || "no name"}${ticked ? ", ticked" : ""}`,
    onclick: () => localPeek(p, open ? null : n.key),
  }, n.name || "No name", n.plays.length > 1 && el("span", {}, localCount(n.plays.length)));
}

function localOtherNames(p, names) {
  const ticked = names.filter((n) => p.mine.has(n.key)).length;
  const open = p.others && names.find((n) => p.peek === n.key);
  return el("div", { class: "local-others" },
    el("button", {
      class: "link", "aria-expanded": String(!!p.others),
      onclick: () => {
        p.others = !p.others;
        render();
      },
    }, p.others ? "Hide the other names" : `${localCount(names.length)} other names${ticked ? `, ${localCount(ticked)} ticked` : ""}`),
    p.others && el("div", { class: "local-chips" }, names.map((n) => localNameChip(p, n))),
    open && el("ul", { class: "local-names" }, localNameRow(p, open)));
}

function localNamesStep(p) {
  const names = localNames(p);
  const often = names.filter((n, i) => n.account || (n.plays.length > LOCAL_FEW_PLAYS && i < LOCAL_NAME_ROWS));
  const rest = names.filter((n) => !often.includes(n));
  // folding away one or two saves nothing
  const rows = often.length + rest.length <= LOCAL_NAME_ROWS ? names : often;
  return [
    el("p", { class: "say" }, "Which of these are you?"),
    el("p", { class: "lead" }, "Some plays here are under other names. Tick only the ones you played under."),
    el("div", { class: "local-cols" },
      el("div", { class: "local-main" },
        el("ul", { class: "local-names" }, rows.map((n) => localNameRow(p, n))),
        rows !== names && localOtherNames(p, rest)),
      el("div", { class: "local-side" },
        el("p", { class: "caption" }, "Plays under the names you leave out aren't sent."),
        el("div", { class: "local-go" },
          el("button", {
            class: "primary",
            onclick: () => {
              Object.assign(p, { step: "review", tab: null, at: 0 });
              scroller().scrollTop = 0;
              render();
            },
          }, "Continue"),
          boxDoodle()))),
  ];
}

function localReview(p) {
  const { go, best, maps, left } = localOffer(p);
  const tab = left.length ? p.tab ?? (best.size ? "go" : "left") : "go";
  const others = localNames(p).filter((n) => !n.account);
  const mine = [snapshot.connection.username, ...others.filter((n) => p.mine.has(n.key)).map((n) => n.name || "No name")];
  const byId = new Map(p.picked.size ? go.map((x) => [x.id, x]) : []);
  // one picked under a name that was unticked after isn't sent
  const picks = [...p.picked].map((id) => byId.get(id)).filter(Boolean);
  const rows = tab === "left" ? left.filter((x) => localFound(p.q, x.play)) : maps.filter(([x]) => localFound(p.q, x));
  const row = tab === "left"
    ? ({ play, why }) => localRow(play, LOCAL_LEFT[why](play), why === "better" && p.picked.has(play.id) ? "in" : "",
      why === "better" ? localPick(p, play) : why === "refused" && localScore(play.osu_score))
    : (plays) => localMapRow(p, plays, best);
  // only the big button sends. The newest go in last, so the covers on top are the list's first ones
  const pickBest = () => {
    p.picked = new Set([...p.picked, ...maps.flat().filter((x) => best.has(x.id)).map((x) => x.id).reverse()]);
    render();
  };
  const toAdd = [...best.keys()].filter((id) => !p.picked.has(id)).length;
  const groups = Object.keys(LOCAL_LEFT_GROUPS).map((why) => [why, left.filter((x) => x.why === why).length]).filter(([, n]) => n);
  return [
    el("p", { class: "say" }, best.size ? "Which plays?" : go.length ? "Your best plays are already sent." : "No plays to send."),
    el("div", { class: "local-cols local-pick" },
      el("div", { class: "local-main" },
        p.plays.length > LOCAL_ROWS && localSearch(p),
        left.length > 0 && localTabs([["go", "To send", best.size], ["left", "Left out", left.length]], tab),
        tab === "left" && groups.length > 1 && el("p", { class: "local-why" }, groups.map(([why, n]) => el("span", {}, `${LOCAL_LEFT_GROUPS[why]} `, el("b", {}, localCount(n))))),
        rows.length ? localList(rows, row) : (p.q || left.length > 0) && el("p", { class: "caption" }, p.q ? "No plays match." : "Nothing to send."),
        el("div", { class: "local-facts" },
          p.known > 0 && localFact("Already on Mania Tracker", localCount(p.known)),
          others.length > 0 && el("div", { class: "local-fact" },
            el("span", {}, "Played as ", el("b", {}, mine.join(", "))),
            el("button", { class: "link", onclick: () => { p.step = "names"; render(); } }, "Change"))),
        localUnseen(p) && el("p", { class: "caption" }, localUnseen(p)),
        localAgain()),
      go.length > 0 && el("div", { class: "local-side local-pack" },
        localPicks(p, picks),
        el("div", { class: "go" },
          picks.length > 0 && el("button", { class: "primary", onclick: () => sendLocal(go.filter((x) => p.picked.has(x.id))) }, `Send ${localPlays(picks.length)}`),
          best.size > 1 && toAdd > 0 && el("p", { class: "caption" }, "The best per map, rate and mods."),
          (best.size > 1 || picks.length > 1) && el("div", { class: "all" },
            best.size > 1 && toAdd > 0 && el("button", { class: "link", onclick: pickBest }, `Add all ${localCount(best.size)} best`),
            picks.length > 1 && el("button", { class: "link", onclick: () => { p.picked = new Set(); render(); } }, "Empty the box"))))),
  ];
}

function localBar(job) {
  const { n, of } = localProgress(job);
  return el("div", {
    class: `local-bar${job.paused && !localAllSent(job) ? " paused" : ""}`, role: "progressbar", "aria-label": localAllSent(job) ? "Local plays processed" : "Local plays sent",
    "aria-valuemin": 0, "aria-valuemax": of, "aria-valuenow": n,
  }, el("i", { style: `width: ${of ? (100 * n) / of : 0}%` }));
}

// the plays stay in the order they go and are marked where they are, so nothing moves while it sends
function localSending() {
  const job = localJob;
  const { count } = job;
  const rest = job.plays.size - job.uploaded;
  const allSent = localAllSent(job);
  const { n, of, text } = localProgress(job);
  const tab = localPage.tab ?? (job.over && count.taken ? "taken" : "all");
  const tabs = [["all", "All", job.plays.size], ["taken", "Blocked", count.taken], ["review", "Not counted", count.review], ["failed", "Not sent", count.failed]].filter(([key, , n]) => key === "all" || n);
  const rows = [...job.plays.values()].filter((x) => tab === "all" || job.results.get(x.id) === tab);
  const row = (play) => {
    const result = job.results.get(play.id);
    if (tab === "all") return localRow(play, null, result, el("span", { class: "mark" }, LOCAL_MARKS[result]));
    // a blocked one's note is the score that has it
    const note = job.notes.get(play.id);
    return result === "taken" ? localRow(play, LOCAL_RESULTS.taken, result, localScore(note)) : localRow(play, note ?? LOCAL_RESULTS[result], result);
  };
  const profile = job.over && snapshot.connection.username && `${snapshot.connection.origin}/player/${encodeURIComponent(snapshot.connection.username)}`;
  const fact = (key, label, cls) => (!job.over || count[key] > 0) && localFact(label, localCount(count[key]), count[key] ? cls : "");
  return [
    el("p", { class: "say" }, job.over || (allSent && job.stopped) ? `${localHeadline(job)}.` : allSent ? "Your plays are sent." : job.paused ? "Paused" : "Sending your plays"),
    !job.over && el("p", { class: "lead" }, allSent
      ? "Mania Tracker is still going through them, which can take a while. You can close Hashi, the results will be here when you open it again."
      : "You can keep playing, plays you finish now go first. If you close Hashi, the rest go the next time it's open."),
    el("div", { class: "local-cols" },
      el("div", { class: "local-side" },
        !job.over && [
          localBar(job),
          el("p", { class: "local-left" }, el("b", {}, `${localCount(n)} of ${localCount(of)} ${text}`)),
        ],
        el("div", { class: "local-facts" },
          fact("sent", "On your profile", "good"),
          fact("already", "Already tracked", ""),
          fact("taken", "Blocked", "bad"),
          (job.over || count.review > 0) && fact("review", "Not counted", ""),
          fact("failed", "Couldn't be sent", "warn"),
          job.stopped && rest > 0 && localFact("Not sent yet", localCount(rest))),
        el("div", { class: "local-go" },
          job.over
            ? job.stopped
              ? el("button", { class: "key go", onclick: () => { dropLocal(); openLocal(); scanLocal(); render(); } }, "Start again")
              : profile && el("a", { class: "link", href: profile, target: "_blank", rel: "noreferrer" }, "Your profile on Mania Tracker")
            : !allSent && [
                el("button", {
                  class: `key${job.paused ? " go" : ""}`,
                  onclick: () => {
                    job.paused = !job.paused;
                    tellLocal(job.paused ? "pause" : "resume");
                    render();
                  },
                }, job.paused ? "Resume" : "Pause"),
                el("button", { class: "link", onclick: () => tellLocal("stop") }, "Stop"),
              ],
          boxDoodle())),
      el("div", { class: "local-main" },
        localTabs(tabs, tab),
        localList(rows, row))),
  ];
}

function localView() {
  const p = localPage;
  return el("div", { class: "settings local" },
    el("div", { class: "head" },
      el("p", { class: "group" }, "Local plays"),
      el("button", { class: "link back", onclick: closeLocal }, "Back to settings")),
    p.step === "send" ? localSending() : p.step === "start" ? localStart(p) : !p.plays || (!p.plays.length && !p.known) ? localScan(p) : p.step === "names" ? localNamesStep(p) : localReview(p));
}

function localSetting() {
  if (!snapshot.localPlays) return null;
  const going = localRunning() && localProgress(localJob);
  return el("div", { class: "setting" },
    el("div", { class: "text" },
      el("span", { class: "title" }, "Local plays"),
      el("span", { class: "line" }, going
        ? `${localCount(going.n)} of ${localCount(going.of)} ${going.text}.`
        : localJob ? `${localHeadline(localJob)}.` : "Sends the plays osu! already has saved on this computer.")),
    el("button", { class: "key go", onclick: () => openLocal() }, "Open"));
}
