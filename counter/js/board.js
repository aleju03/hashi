// a map's leaderboard. follow: it's the map selected in osu!, and changes with it
const STANDING_PX = 44;
let board = null;
let boardTimer = 0;

// which of a map's boards: speed "ht", "dt" or none (nomod and DT together), plus Invert, Hold Off, No Release
const boardKey = (b) => `${b.md5}?speed=${b.speed ?? ""}&mods=${(b.mods ?? []).join(",")}`;
const BOARD_PAGE = 50;
const BOARD_MODS = { HT: "Half Time", DT: "Double Time", HO: "Hold Off", IN: "Invert", NR: "No Release" };
const boardMods = (b) => [b.speed?.toUpperCase(), ...(b.mods ?? [])].filter(Boolean);
function nobodyPlayed(b) {
  const mods = boardMods(b).map((m) => BOARD_MODS[m] ?? m);
  return `Nobody has played this map${mods.length ? ` with ${mods.join(" and ")}` : ""} yet.`;
}
const boardFilters = (b) => `&offset=${b.offset}&country=${b.country ?? ""}&friends=${b.friends ? 1 : 0}${b.q ? `&q=${encodeURIComponent(b.q)}` : ""}`;
const countryNames = (() => {
  try { return new Intl.DisplayNames(["en"], { type: "region" }); } catch { return null; }
})();
const isRegion = (code) => code?.startsWith("R-");
const countryName = (code) => (isRegion(code) ? REGIONS.find((r) => r.code === code)?.name ?? code : countryNames?.of(code) ?? code);
function regionFlag(code) {
  const [box, path] = REGION_SHAPES[code] ?? [];
  const node = el("span", { class: "flag region", "aria-hidden": "true" });
  if (path) node.append(svg("svg", { viewBox: box }, svg("path", { d: path, fill: "currentColor", "fill-rule": "evenodd" })));
  return node;
}
// `slot` keeps one image per place it's drawn in
const flag = (code, slot) => isRegion(code) ? regionFlag(code) : rowImg(`flag ${slot}`, {
  class: "flag", src: `https://osu.ppy.sh/images/flags/${code}.png`, alt: "", onerror: (ev) => ev.target.remove(),
});

// same as the helper's for the selected map
function modVariant(mods) {
  const has = (...l) => mods.some((m) => l.includes(m));
  return { speed: has("HT", "DC") ? "ht" : has("DT", "NC") ? "dt" : null, mods: ["HO", "IN", "NR"].filter((m) => has(m)) };
}

// mine: open on the page with your own row. from: the first row shown, the wheel moves it a row at a time
function openBoard(map, follow = false, mine = false, variant = map) {
  goalsOpen = false;
  settingsOpen = notesOpen = reportOpen = false;
  analysis = maker = null;
  dropTrainer();
  dropCutter();
  skinPage = profilePage = null;
  setBoard(map, follow, mine, variant);
  render();
}

// the board alone, nothing else closed and no redraw: the overlay sets it up while drawing
function setBoard(map, follow = false, mine = false, variant = map) {
  clearTimeout(boardTimer);
  // the country or friends picked last time stay picked
  board = {
    map, follow, mine, md5: map.md5, speed: variant.speed ?? null, mods: variant.mods ?? [],
    data: null, error: null, from: 0, wheel: 0, perPage: board?.perPage ?? 8, seen: acceptedOn(map.md5),
    offset: 0, country: board?.country ?? null, friends: board?.friends ?? false, q: "",
    countries: board?.countries ?? null, selfCountry: board?.selfCountry ?? null,
  };
  loadBoard();
}

function closeBoard() {
  clearTimeout(board?.searchTimer);
  board = null;
  clearTimeout(boardTimer);
  render();
}

function acceptedOn(md5) {
  return snapshot.plays.filter((p) => p.md5 === md5 && p.receipt?.state === "accepted").length;
}

async function loadBoard() {
  const want = board;
  if (!want) return;
  // a following board changes in place, only the last ask counts
  const ask = want.asked = (want.asked ?? 0) + 1;
  const current = () => board === want && want.asked === ask;
  want.loading = true;
  try {
    const res = await fetch(`${BRIDGE}/leaderboard/${boardKey(want)}${boardFilters(want)}`);
    const body = await res.json().catch(() => ({}));
    if (!current()) return;
    if (res.ok) {
      want.data = body;
      want.error = null;
      if (body.unknown) boardless.add(want.md5);
      if (body.countries) want.countries = body.countries;
      if (body.selfCountry) want.selfCountry = body.selfCountry;
      if (body.url) want.siteUrl = body.url;
    } else {
      want.error = body.error ?? "Couldn't load the leaderboard.";
    }
  } catch {
    if (current()) want.error = "Lost Hashi's helper.";
  }
  if (!current()) return;
  want.loading = false;
  render();
}

// called on every render, follows the selection and new plays on the map
function boardChanged() {
  if (!board) return;
  const selected = snapshot.reader.map;
  if (board.follow && selected && boardKey(selected) !== boardKey(board)) {
    board.map = selected;
    board.md5 = selected.md5;
    board.speed = selected.speed ?? null;
    board.mods = selected.mods ?? [];
    board.data = board.error = null;
    board.from = board.offset = 0;
    board.countries = null;
    board.seen = acceptedOn(selected.md5);
    // whatever is on its way is for the map before
    board.asked = (board.asked ?? 0) + 1;
    clearTimeout(boardTimer);
    // scrolling through song select shouldn't ask for every map on the way
    boardTimer = setTimeout(loadBoard, 500);
    return;
  }
  const seen = acceptedOn(board.md5);
  if (seen !== board.seen) {
    board.seen = seen;
    loadBoard();
  }
}

const GRADES = { XH: ["SS", "silver"], X: ["SS", "ss"], SH: ["S", "silver"], S: ["S", "gold"], A: ["A", "a"], B: ["B", "b"], C: ["C", "c"], D: ["D", "d"], F: ["F", "d"] };

function ago(iso) {
  const s = (Date.now() - new Date(iso)) / 1000;
  if (!(s >= 0)) return "";
  for (const [n, unit] of [[31536000, "y"], [2592000, "mo"], [86400, "d"], [3600, "h"], [60, "m"]]) {
    if (s >= n) return `${Math.floor(s / n)}${unit} ago`;
  }
  return "now";
}

// reused across redraws, a new <img> is blank until it decodes. one per player, not per src: players
// without an avatar of their own share a picture and a node can only be in one row
const rowImages = new Map();
const ROW_IMAGES_KEPT = 600;

function rowImg(key, attrs) {
  let img = rowImages.get(key);
  if (!img || img.getAttribute("src") !== attrs.src) {
    img = el("img", attrs);
    if (rowImages.size >= ROW_IMAGES_KEPT) rowImages.delete(rowImages.keys().next().value);
    rowImages.set(key, img);
  }
  return img;
}

const JUDGE_NAMES = { lazer: ["Perfect", "Great", "Good", "Ok", "Meh", "Miss"], stable: ["MAX", "300", "200", "100", "50", "Miss"] };
const boardRowKey = (e) => String(e.userId ?? e.username);

// a row opens to its score, and closes again
function toggleBoardRow(e, ev) {
  if (ev.target.closest("a, button")) return;
  board.open = board.open === boardRowKey(e) ? null : boardRowKey(e);
  render();
}

function scoreDetail(e) {
  const num = (x) => (typeof x === "number" ? x.toLocaleString("en-US") : null);
  const names = JUDGE_NAMES[e.lazer ? "lazer" : "stable"];
  const stat = (label, value) => value && el("span", { class: "stat" }, el("small", {}, label), el("b", {}, value));
  const when = e.playedAt && new Date(e.playedAt).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
  const judged = e.counts?.reduce((a, b) => a + b, 0);
  return el("div", { class: "score-detail" },
    el("div", { class: "stats" },
      stat("Score", num(e.score)),
      stat("Combo", typeof e.maxCombo === "number" && `${num(e.maxCombo)}x`),
      stat("pp", typeof e.pp === "number" && String(Math.round(e.pp))),
      el("span", { class: "where" }, [e.lazer ? "lazer" : "stable", when].filter(Boolean).join(" · "))),
    judged > 0 && [
      // how the judgements split, a thin bar to read before the numbers
      el("div", { class: "spread" }, e.counts.map((c, i) => c > 0 && el("i", { class: `j${i + 1}`, style: `flex-grow: ${c}` }))),
      el("ul", { class: "counts" }, e.counts.map((c, i) => el("li", { class: `j${i + 1}${c ? "" : " none"}` }, el("small", {}, names[i]), el("b", {}, num(c))))),
    ],
    el("div", { class: "links" },
      e.replayUrl && el("a", { href: e.replayUrl, target: "_blank", rel: "noreferrer" }, "Watch replay"),
      el("a", { href: `${snapshot.connection.origin}/player/${encodeURIComponent(e.username)}`, target: "_blank", rel: "noreferrer" }, "Profile")));
}

// the same mark as on the site, for a play sent from the ones osu! had saved
function importedMark() {
  const mark = el("span", { class: "imported", role: "img", title: "Imported from local plays", "aria-label": "Imported from local plays" });
  mark.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path class="cloud" d="M8 17.7a4.1 4.1 0 0 1-.7-8.14 5.2 5.2 0 0 1 9.9.9 3.7 3.7 0 0 1-.6 7.24z"/><path d="M12 15.7v-4.6M9.9 12.9l2.1-2.1 2.1 2.1"/></svg>';
  return mark;
}

function standing(e, mine) {
  const [grade, tone] = GRADES[e.grade] ?? [e.grade, "d"];
  const name = e.username === snapshot.connection.username;
  const open = board.open === boardRowKey(e);
  return [el("li", { class: `standing${name ? " me" : ""}${mine ? " mine" : ""}${open ? " open" : ""}`, onclick: (ev) => toggleBoardRow(e, ev) },
    el("span", { class: "pos" }, `#${e.position ?? "?"}`),
    grade && el("span", { class: `grade ${tone}` }, grade),
    lookFace("avatar", e.avatarUrl && rowImg(`avatar ${e.userId ?? e.username}`, { src: e.avatarUrl, alt: "", loading: "lazy" }), rowLook(e)?.frame, 26, { key: `row ${e.userId}` }),
    el("span", { class: "player", style: e.avatarAccent && `--name: ${e.avatarAccent}` }, styledName(e.username, rowLook(e)?.name)),
    e.imported ? importedMark() : e.app === "mania-bridge" && rowImg(`app ${e.userId ?? e.username}`, { class: "app", src: "images/app.svg", alt: "", title: "Sent with Hashi" }),
    el("span", { class: "mods" }, e.mods.filter((m) => m !== "CL").map((m) => modBadge(m, { rate: e.rate }))),
    el("span", { class: "acc" }, typeof e.accuracy === "number" ? `${accText(e.accuracy)}%` : ""),
    el("span", { class: "when", title: e.playedAt ? new Date(e.playedAt).toLocaleString() : null }, e.playedAt ? ago(e.playedAt) : "")),
  open && el("li", { class: "standing-detail" }, scoreDetail(e))];
}

function boardFilter(change) {
  change(board);
  board.offset = board.from = 0;
  board.mine = false;
  loadBoard();
  render();
}

// kept across redraws, which take it out of the page and its focus with it, so it's given back
function boardSearch() {
  const keep = (ev) => (board.caret = [ev.target.selectionStart, ev.target.selectionEnd]);
  const input = (board.searchField ??= el("input", {
    class: "board-search", type: "search", spellcheck: "false", maxlength: 32, placeholder: "Search players", "aria-label": "Search players",
    onfocus: () => (board.typing = true),
    // a redraw takes it out and puts it back focused, only a focus that stays gone is the player leaving
    onblur: () => setTimeout(() => document.activeElement !== board?.searchField && board && (board.typing = false), 0),
    onkeyup: keep,
    onclick: keep,
    oninput: (ev) => {
      keep(ev);
      const q = ev.target.value.trim();
      const b = board;
      clearTimeout(b.searchTimer);
      // the board can be closed, or another opened, before it fires
      b.searchTimer = setTimeout(() => board === b && q !== b.q && boardFilter((x) => (x.q = q)), 250);
    },
  }));
  if (board.typing) {
    requestAnimationFrame(() => {
      if (!input.isConnected || document.activeElement === input) return;
      input.focus();
      if (board.caret) input.setSelectionRange(...board.caret);
    });
  }
  return input;
}

const CARET = `<path d="M2.5 4l2.5 2.5 2.5-2.5" stroke-linecap="round" stroke-linejoin="round"/>`;

// as Mania Tracker lists them: a region once it holds players from two countries, and a subregion
// only when it isn't its whole continent's board again
function boardPlaces(countries, own) {
  const tally = (region) => {
    const members = countries.filter((c) => region.countries.includes(c.code));
    return { code: region.code, region, places: members.length, count: members.reduce((sum, c) => sum + c.count, 0) };
  };
  const byName = (a, b) => a.region.name.localeCompare(b.region.name);
  const continents = REGIONS.filter((r) => r.group === "continent").map(tally).filter((t) => t.places > 1).sort(byName);
  const subregions = REGIONS.filter((r) => r.group === "region").map(tally)
    .filter((t) => t.places > 1 && !continents.some((c) => c.count === t.count && t.region.countries.every((x) => c.region.countries.includes(x))))
    .sort(byName);
  return [["Continents", continents], ["Subregions", subregions], ["Countries", countries.filter((c) => c.code !== own)]].filter(([, list]) => list.length);
}

// the list is kept while it's open, so a redraw doesn't scroll it back to the top
function boardCountries(groups, picked) {
  const key = `${groups.map(([, list]) => list.map((c) => c.code).join()).join(" ")} ${picked}`;
  if (board.countryList?.key === key) return board.countryList.node;
  const item = (c) => el("li", {},
    el("button", {
      class: c.code === picked ? "on" : "",
      role: "option",
      "aria-selected": String(c.code === picked),
      onclick: () => boardFilter((b) => {
        b.countriesOpen = false;
        b.friends = false;
        b.country = c.code;
      }),
    }, el("span", {}, isRegion(c.code) ? regionFlag(c.code) : el("img", { class: "flag", src: `https://osu.ppy.sh/images/flags/${c.code}.png`, alt: "", onerror: (ev) => ev.target.remove() }), countryName(c.code)), el("b", {}, c.count)));
  const node = el("ul", { class: "board-countries", role: "listbox", "aria-label": "Country or region" },
    groups.map(([title, list]) => [groups.length > 1 && el("li", { class: "board-group", role: "presentation" }, title), list.map(item)]));
  board.countryList = { key, node };
  return node;
}

const closeCountries = () => {
  board.countriesOpen = false;
  render();
};
document.addEventListener("pointerdown", (e) => board?.countriesOpen && !e.target.closest(".board-pick") && closeCountries());
document.addEventListener("keydown", (e) => e.key === "Escape" && board?.countriesOpen && closeCountries());

const SEARCH = `<circle cx="4.2" cy="4.2" r="3.4"/><path d="M6.7 6.7l2.8 2.8" stroke-linecap="round"/>`;

function boardScope() {
  if (board.searching || board.q) {
    return el("div", { class: "board-filters" },
      boardSearch(),
      el("button", {
        class: "link",
        onclick: () => {
          board.searching = board.typing = false;
          board.searchField.value = "";
          clearTimeout(board.searchTimer);
          if (board.q) boardFilter((b) => (b.q = ""));
          else render();
        },
      }, "Done"));
  }
  const own = board.selfCountry;
  const scope = board.friends ? "friends" : board.country ?? "all";
  const groups = boardPlaces(board.countries ?? [], own);
  const picked = board.country && board.country !== own ? board.country : "";
  return el("div", { class: "board-filters" },
    segs([["all", "Global"], ...(own ? [[own, [flag(own, "own"), countryName(own)]]] : []), ["friends", "Friends"]], scope,
      (s) => boardFilter((b) => {
        b.friends = s === "friends";
        b.country = s === "all" || s === "friends" ? null : s;
      }), "Whose plays"),
    (groups.length > 0 || picked) && el("div", { class: "board-pick" },
      el("div", { class: "segs" },
        el("button", {
          class: `seg${picked ? " on" : ""}`,
          "aria-expanded": String(!!board.countriesOpen),
          onclick: () => {
            board.countriesOpen = !board.countriesOpen;
            render();
          },
        }, picked ? [flag(picked, "picked"), countryName(picked)] : "Countries", icon(CARET))),
      board.countriesOpen && boardCountries(groups, picked)),
    el("div", { class: "segs" },
      el("button", {
        class: "seg", title: "Search players", "aria-label": "Search players",
        onclick: () => {
          board.searching = board.typing = true;
          render();
        },
      }, icon(SEARCH))));
}

function boardView() {
  const { map, data } = board;
  const title = data?.title ?? map.title ?? "Unknown";
  const diff = diffName(map.keys, data?.version ?? map.version);
  const players = data?.entries?.length ? `${data.total} ${data.total === 1 ? "player" : "players"}` : null;
  const head = el("div", { class: "head" },
    el("p", { class: "say" }, "Leaderboard", board.follow && el("span", { class: "following", title: "It changes with the map selected in osu!" }, "Selected in osu!")),
    el("button", { class: "link back", onclick: closeBoard }, "Back to plays"));
  const about = el("div", { class: "map" },
    el("div", { class: "name" },
      data?.url
        ? el("a", { class: "title", href: data.url, target: "_blank", rel: "noreferrer", title: "Open on Mania Tracker" }, title)
        : el("span", { class: "title" }, title),
      el("span", { class: "artist" }, data?.artist ?? map.artist)),
    el("div", { class: "facts" },
      diff && el("span", {}, diff),
      boardMods(board).length > 0 && el("span", { class: "mods", title: "Only plays with these mods" }, boardMods(board).map((m) => modBadge(m))),
      players && el("span", { class: "players" }, players)));
  const filtered = board.friends || board.country || board.q;
  const scope = data && !data.unsupported && !data.unknown && boardScope();

  let body;
  if (board.error) {
    body = el("p", { class: "status bad" }, board.error, " ", el("button", { class: "link", onclick: () => { board.error = null; loadBoard(); render(); } }, "Try again"));
  } else if (!data) {
    body = el("p", { class: "doing" }, el("i", { class: "spinner", style: `animation-delay: -${Date.now() % SPIN_MS}ms` }), "Loading");
  } else if (data.unsupported) {
    body = el("p", { class: "lead" }, "Mania Tracker can't show leaderboards here yet.");
  } else if (data.unknown) {
    body = el("p", { class: "lead" }, "Mania Tracker has no leaderboard for this map.");
  } else if (data.friendsNotLoaded) {
    body = el("p", { class: "lead" }, "Load your osu! friends on Mania Tracker first, from a map's leaderboard there.",
      board.siteUrl && [" ", el("a", { class: "link", href: board.siteUrl, target: "_blank", rel: "noreferrer" }, "Open this map there")]);
  } else if (!data.entries.length) {
    body = el("p", { class: "lead" }, filtered ? "No tracked plays match." : nobodyPlayed(board));
  } else {
    const last = Math.max(0, data.entries.length - board.perPage);
    // kept until the list moves, the page size can still change once it's drawn
    const at = board.mine ? data.entries.findIndex((e) => e.username === snapshot.connection.username) : -1;
    if (at >= 0) board.from = Math.floor(at / board.perPage) * board.perPage;
    board.from = Math.max(0, Math.min(board.from, last));
    const from = board.from;
    const shown = data.entries.slice(from, from + board.perPage);
    const move = (by) => {
      const to = Math.max(0, Math.min(board.from + by, last));
      if (to === board.from) return;
      board.from = to;
      board.mine = false;
      render();
    };
    const more = data.offset + data.entries.length < data.total;
    const page = (dir) => {
      if (dir > 0 && from >= last && more) board.offset += BOARD_PAGE;
      else if (dir < 0 && from === 0 && data.offset > 0) board.offset -= BOARD_PAGE;
      else return move(dir * board.perPage);
      board.from = dir > 0 ? 0 : Number.MAX_SAFE_INTEGER;
      board.mine = false;
      loadBoard();
    };
    // a row per row's height of wheel, so a trackpad's small steps add up
    const wheel = (e) => {
      if (!e.deltaY) return;
      if (Math.sign(e.deltaY) !== Math.sign(board.wheel)) board.wheel = 0;
      board.wheel += e.deltaY;
      const rows = Math.trunc(board.wheel / STANDING_PX);
      board.wheel -= rows * STANDING_PX;
      // past either end the window scrolls as usual
      if (e.deltaY < 0 ? from > 0 : from < last) e.preventDefault();
      move(rows);
    };
    body = el("div", { class: "history" },
      el("ol", { class: "standings", onwheel: wheel },
        shown.map((e) => standing(e)),
        data.self && standing(data.self, true)),
      el("div", { class: "pager" },
        el("button", { class: "link", disabled: board.loading || (from === 0 && data.offset === 0), onclick: () => page(-1) }, "Previous"),
        el("span", {}, `${data.offset + from + 1}–${data.offset + from + shown.length} of ${data.total}`),
        el("button", { class: "link", disabled: board.loading || (from >= last && !more), onclick: () => page(1) }, "Next")));
  }
  return el("div", { class: "board" }, head, el("div", { class: "board-top" }, about, scope), body);
}
