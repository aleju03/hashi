let skinPage = null;
const SKIN_KEYS = [4, 5, 6, 7, 8, 9, 10].map((k) => [k, `${k}K`]);
// the notes picked last, generated, long notes or the selected map; a play's own only for that play
const SKIN_SOURCE = "hashi-skin-source";
const SKIN_WHY = {
  lazer: "Couldn't read lazer's skin. In lazer, open the skin editor, then File, Edit externally, and it shows here while that's open.",
  builtin: "Lazer's built-in skins aren't shown here, only ones you've imported.",
  missing: "Can't find this skin's folder in osu!'s Skins.",
  unknown: "Open osu! to see your skin here.",
  etterna: "Set Etterna up from an osu! skin first, in the settings.",
};

// which game the page edits for, on every load of the skin
const skinFor = (page) => `?for=${page.ett ? "etterna" : "osu"}`;

// from: a play to watch (id), where in its map to start (map ms), and the analysis to go back to.
// ett: edits for Etterna's noteskin only, by default while Etterna is the game shown
function openSkin(from = null, ett = !from && etternaShown(snapshot.reader)) {
  const back = from && analysis;
  settingsOpen = goalsOpen = notesOpen = reportOpen = false;
  profilePage = null;
  analysis = maker = null;
  dropTrainer();
  dropCutter();
  board = null;
  clearTimeout(boardTimer);
  const keys = Math.round((from ? from.keys : null) ?? (ett ? etternaMap()?.keys : snapshot.reader.map?.keys) ?? snapshot.plays[0]?.play.keys ?? 4);
  skinPage = {
    ett,
    source: from ? "play" : ["mix", "lns", "selected"].find((s) => s === stored(SKIN_SOURCE, "mix")) ?? "mix", play: from, back, map: null,
    keys: keys >= 4 && keys <= 10 ? keys : 4, info: null, stamp: Date.now(), loading: true, error: null,
    // kept across renders so the running preview isn't torn down by every update
    canvas: el("canvas", {
      class: "skin-shot", width: 1280, height: 720,
      // a picture dragged beside the stage isn't a click on the preview
      onclick: () => (skinPage.noPause ? (skinPage.noPause = false) : skinPause(skinPage)),
      onpointerdown: (ev) => skinSideDrag(skinPage, ev),
      onpointermove: (ev) => skinSideCursor(skinPage, ev),
      ondragover: (ev) => skinSideDragOver(skinPage, ev),
      ondrop: (ev) => skinSideDrop(skinPage, ev),
      oncontextmenu: (ev) => skinSideMenuOpen(skinPage, ev),
    }),
    fpsNode: el("span", { class: "skin-fps" }),
    live: null, playing: true, speed: stored(SKIN_SPEED, 24),
    get scroll() {
      return skinSpeedMs(this.speed, skinHit(this));
    },
  };
  render();
  loadSkin();
  watchSkin(skinPage);
}

// Edit externally starting or ending, or another skin picked in the game
async function watchSkin(page) {
  while (skinPage === page) {
    await new Promise((r) => setTimeout(r, 2000));
    if (skinPage !== page || document.hidden || page.loading || page.applying) continue;
    let info;
    try {
      info = await (await fetch(`${BRIDGE}/skin${skinFor(page)}`)).json();
    } catch {
      continue;
    }
    if (skinPage !== page || page.loading || page.applying) continue;
    const was = page.info ?? {};
    if (info.found !== was.found || info.folder !== was.folder || info.why !== was.why) {
      // edits are made against one skin; Edit externally moves the same skin to another folder
      loadSkin(info.name !== was.name || info.client !== was.client);
    }
    else if (JSON.stringify(info.gameSize) !== JSON.stringify(was.gameSize)) {
      page.info.gameSize = info.gameSize;
      if (page.live) refreshSkin(page);
      render();
    }
  }
}

// another skin starts from what's applied to it, and its images aren't the last one's
function skinForget(page) {
  Object.assign(page, { edits: {}, history: {}, wide: null, sideArt: null, sideMasks: null, blanks: null, sideMenu: null, sideError: null, sideNote: null });
}

const STAGE = `<path d="M.5 .5v9M9.5 .5v9"/><circle cx="2.9" cy="7.6" r="1.3"/><circle cx="7.1" cy="7.6" r="1.3"/><rect x="1.6" y="3.4" width="2.6" height="1.4" rx=".5" fill="currentColor" stroke="none"/><rect x="5.8" y=".8" width="2.6" height="1.4" rx=".5" fill="currentColor" stroke="none"/>`;

function closeSkin() {
  const back = skinPage?.back;
  if (skinPage?.ett) fetch(`${BRIDGE}/skin?for=osu`).catch(() => {});
  skinPage = null;
  if (back) analysis = back;
  render();
}

// the Etterna setup's skin picker, in the settings
function skinToEtterna() {
  closeSkin();
  if (!settingsOpen) toggleSettings();
  openEtterna();
  ettPage.fromSkin = true;
}

const skinSwappable = (p) => p.live && !p.loading && !SKIN_FREEZE && p.live.scene.columns.length === p.keys;

async function skinSource(p, source, picked = false) {
  p.want = source;
  if (picked && source !== "play") store(SKIN_SOURCE, source);
  if (source === "mix" || source === "lns") {
    p.source = source;
    p.map = p.error = p.noMap = null;
    if (!skinSwappable(p)) return showSkin(p);
    swapSkinChart(p);
    return render();
  }
  if (source === "selected") p.followed = skinSelectedKey(p);
  // a failed read leaves the preview as it was
  try {
    const query = source === "play" ? `?play=${encodeURIComponent(p.play.id)}` : p.ett ? "?for=etterna" : "";
    const res = await fetch(`${BRIDGE}/skin/chart${query}`);
    const body = await res.json();
    if (skinPage !== p || p.want !== source) return;
    if (!res.ok) throw new Error(body.error);
    p.source = source;
    p.error = p.noMap = null;
    p.map = { ...body, from: source === "play" ? p.play.from : body.notes[0][1] };
    p.keys = body.keys;
    if (skinSwappable(p)) {
      swapSkinChart(p);
      return render();
    }
  } catch (e) {
    if (skinPage !== p || p.want !== source) return;
    p.noMap = e.message || "Couldn't read the map.";
    if (p.live && p.source !== source) return render();
    p.source = "mix";
    p.map = null;
  }
  showSkin(p);
}

// runs on every render; `followed` is set before the read, so a map that fails isn't read again
function skinFollow() {
  const p = skinPage;
  const key = p && skinSelectedKey(p);
  if (!p || (p.want ?? p.source) !== "selected" || !key || p.loading || !p.info?.found) return;
  if (key === p.followed) return;
  skinSource(p, "selected");
}

// the map picked in the game the skin is for: Etterna's chart when it's made for Etterna
function skinSelectedKey(p) {
  if (p.ett) return etternaMap()?.chart ?? null;
  return snapshot.reader.map ? boardKey(snapshot.reader.map) : null;
}

// `forget` drops the last skin's edits, just before the new one's applied edits come back
async function loadSkin(forget = false) {
  const page = skinPage;
  page.stamp = Date.now();
  page.loading = true;
  page.error = page.noMap = null;
  render();
  try {
    page.info = await (await fetch(`${BRIDGE}/skin${skinFor(page)}`)).json();
    page.applied = page.info?.found ? await fetch(`${BRIDGE}/skin/applied`).then((r) => r.json()).catch(() => ({})) : {};
  } catch {
    page.error = "Couldn't reach Hashi's helper.";
  }
  if (skinPage !== page) return;
  if (forget) skinForget(page);
  page.edits ??= {};
  for (const [keys, a] of Object.entries(page.applied ?? {})) {
    if (!/^\d+$/.test(keys)) continue;
    if (a?.state && typeof a.state === "object" && !page.edits[keys]) page.edits[keys] = skinRestored(a.state);
  }
  page.wide ??= { percentWidth: page.applied?._accuracy?.percentWidth ?? null };
  if (page.info?.found) return ["mix", "lns"].includes(page.source) ? showSkin(page) : skinSource(page, page.source);
  page.loading = false;
  render();
}

async function showSkin(page) {
  const keys = page.keys;
  page.loading = true;
  render();
  let loaded = null;
  try {
    loaded = await loadSkinScene(page);
  } catch {}
  if (skinPage !== page || page.keys !== keys) return;
  page.loading = false;
  page.error = loaded ? null : "Couldn't draw this skin.";
  if (loaded) startSkinLive(page, loaded);
  render();
}

function skinScroll(p, by) {
  p.speed = Math.min(SKIN_SPEED_MAX, Math.max(SKIN_SPEED_MIN, p.speed + by));
  store(SKIN_SPEED, p.speed);
  // cuts and fades are set in ms, so their length on the skin follows the scroll time
  if (skinEditsJson(p)) refreshSkin(p);
  render();
}

// what the game size window follows, sent when it changes
function skinShare(p) {
  if (!p.info?.gameSize) return;
  const state = JSON.stringify({
    keys: p.keys, at: p.stamp, edits: p.live ? skinEditsJson(p) : "", source: p.source,
    play: p.source === "play" ? p.play?.id : null, from: p.map?.from ?? null, speed: p.speed, playing: p.playing,
  });
  if (state === p.shared) return;
  p.shared = state;
  fetch(`${BRIDGE}/skin/live?state=${encodeURIComponent(state)}`, { method: "POST" }).catch(() => {});
}

function gameSizeText(size) {
  return size === "screen" ? "Open in a full screen window" : `Open in a ${size.width}×${size.height} window`;
}

function skinView() {
  const p = skinPage;
  const info = p.info;
  skinShare(p);
  p.canvas.classList.toggle("loading", p.loading);
  p.canvas.setAttribute("aria-label", info?.found ? `${info.name} in ${p.keys}K` : "");
  return el("div", { class: "skin-page", ondragover: (ev) => skinSideDragOver(skinPage, ev), ondrop: (ev) => skinSideDrop(skinPage, ev) },
    el("div", { class: "head" },
      el("p", { class: "say" }, "Skin editor"),
      el("button", { class: "link back", onclick: closeSkin }, p.back ? "Back to the analysis" : "Back to plays")),
    info?.found && el("p", { class: "caption" }, info.name, info.client === "lazer" && " (lazer)", info.etterna && ", for Etterna",
      info.etterna && [" ", el("button", { class: "link", onclick: skinToEtterna }, "Change")]),
    info && !info.found && el("p", { class: "caption" }, SKIN_WHY[info.why] ?? SKIN_WHY.unknown),
    info?.found && info.unreadable?.length > 0 && !SKIN_FREEZE && skinUnreadable(p),
    p.error && el("p", { class: "status bad" }, p.error),
    info?.found && el("div", { class: "skin-stage" },
    el("div", { class: "skin-tools" },
      segs(SKIN_KEYS, p.keys, (keys) => {
        p.keys = keys;
        if (p.source !== "lns") p.source = "mix";
        p.map = p.noMap = null;
        p.want = p.source;
        showSkin(p);
      }, "Keys"),
      info.gameSize && el("button", {
        class: "link",
        title: "In a window the size osu! draws at, following your changes here",
        onclick: () => fetch(`${BRIDGE}/window/skin`, { method: "POST" }).catch(() => {}),
      }, gameSizeText(info.gameSize)),
      el("button", { class: "link", disabled: p.loading, onclick: loadSkin }, "Load again")),
    !SKIN_FREEZE && el("div", { class: "skin-tools" },
      segs([["mix", "Generated"], ["lns", "Long notes"], ["selected", "Selected map"], ...(p.play ? [["play", "This play"]] : [])], p.source, (s) => skinSource(p, s, true), "Notes"),
      p.noMap ? el("span", { class: "skin-map bad" }, p.noMap) : p.map && el("span", { class: "skin-map" },`${p.map.title ?? "Unknown"}${p.map.version ? ` [${p.map.version}]` : ""}`)),
    !SKIN_FREEZE && el("div", { class: "skin-tools" },
      el("div", { class: "segs" },
        el("button", { class: "seg", onclick: () => skinPause(p) }, p.playing ? "Pause" : "Play")),
      el("div", { class: "segs", title: "Scroll speed" },
        el("button", { class: "seg", disabled: p.speed <= SKIN_SPEED_MIN, "aria-label": "Slower", onclick: () => skinScroll(p, -1) }, "−"),
        el("span", { class: "skin-scroll" }, `Speed ${p.speed}`),
        el("button", { class: "seg", disabled: p.speed >= SKIN_SPEED_MAX, "aria-label": "Faster", onclick: () => skinScroll(p, 1) }, "+"))),
    el("div", { class: "skin-shot-box" }, p.canvas, p.fpsNode),
    // the game size window follows once it's let go
    !SKIN_FREEZE && skinSeekBar(p, () => render())),
    info?.found && p.live && !SKIN_FREEZE && skinEditor(p),
    p.sideMenu && skinSideMenu(p));
}
