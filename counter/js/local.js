// the plays osu! saved before they were sent from here: found on the computer, asked whose they are,
// then sent. Opened from the settings, and drawn in their place.
// Finding and sending them is up to the source, nothing of this shows without one:
//   scan(found)         found({ stable: 12, lazer: 3 }) as it goes, a game that isn't there left out.
//                       Gives [{ id, client, name, at, title, artist, version, keys, mods, rate, accuracy, missing }]
//                       with missing "replay" or "map" where the file isn't there, "tracked" if the site
//                       has the play, "deleted" if the player took it off their profile
//   send(plays, result) result(id, "sent" | "already" | "taken" | "failed") for each.
//                       Gives { pause(), resume(), stop(), done }
let localSource = null;
let localPage = null;
// outlives its page, plays keep going while the player is elsewhere
let localJob = null;

const LOCAL_ROWS = 8;
const LOCAL_RENDER_MS = 500;
const LOCAL_GAMES = [["stable", "osu!stable"], ["lazer", "osu!lazer"]];
const LOCAL_LEFT = {
  you: () => "You left it out",
  name: (p) => `Played as ${p.name || "no name"}`,
  map: () => "The map isn't on this computer",
  replay: () => "Has no replay saved",
  tracked: () => "Already tracked",
  deleted: () => "You deleted it from your profile",
};
const LOCAL_LEFT_GROUPS = { you: "By you", name: "Other names", map: "No map", replay: "No replay", tracked: "Already tracked", deleted: "Deleted" };
const LOCAL_RESULTS = {
  taken: "Another player already has this exact replay",
  failed: "Couldn't be sent",
  already: "Already tracked",
};

const LOCAL_MARKS = { sent: "Sent", already: "Already tracked", taken: "Blocked", failed: "Not sent" };

const localCount = (n) => n.toLocaleString("en-US");
const localPlays = (n) => `${localCount(n)} ${n === 1 ? "play" : "plays"}`;
// as osu! compares names: case aside, and a space is an underscore
const localName = (name) => String(name ?? "").trim().toLowerCase().replaceAll(" ", "_");
const localDate = (at) => new Date(at).toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });

const localRunning = () => !!localJob && !localJob.over;

function openLocal(from = "settings") {
  settingsOpen = true;
  ettPage = null;
  localPage = { from, step: localJob ? "send" : "scan", found: {}, plays: null, mine: new Set(), out: new Set(), q: "", peek: null, tab: null, at: 0 };
  render();
  if (!localJob) scanLocal();
}

function closeLocal() {
  if (localPage?.from === "plays") settingsOpen = false;
  localPage = null;
  if (localJob?.over) localJob = null;
  render();
}

async function scanLocal() {
  const p = localPage;
  p.step = "scan";
  p.error = null;
  try {
    const plays = await localSource.scan((found) => {
      p.found = found;
      if (localPage === p) render();
    });
    p.plays = plays.sort((a, b) => b.at - a.at);
    p.step = localNames(p).some((n) => !n.account) ? "names" : "review";
  } catch {
    p.error = "Couldn't look for your plays.";
  }
  if (localPage === p) render();
}

// every name the plays are under, the account's first, then by how many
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

// each play goes or is left out for one reason, whoever played it first
function localSplit(p) {
  const own = localName(snapshot.connection.username);
  const go = [];
  const left = [];
  for (const play of p.plays) {
    const name = localName(play.name);
    const why = name !== own && !p.mine.has(name) ? "name" : play.missing ?? (p.out.has(play.id) ? "you" : null);
    if (why) left.push({ play, why });
    else go.push(play);
  }
  return { go, left };
}

let localPressed = false;
addEventListener("pointerdown", () => (localPressed = true), true);
for (const name of ["pointerup", "pointercancel", "blur"]) addEventListener(name, () => (localPressed = false), true);

function sendLocal(plays) {
  const job = (localJob = { plays: new Map(plays.map((x) => [x.id, x])), results: new Map(), count: { sent: 0, already: 0, taken: 0, failed: 0 }, paused: false, over: false, stopped: false });
  let drawn = 0;
  let timer = 0;
  const draw = () => {
    // a redraw between the press and the release would take the button away, and the click with it
    if (localPressed) return void (timer = setTimeout(draw, 100));
    drawn = Date.now();
    timer = 0;
    if (localJob === job) render();
  };
  job.run = localSource.send(plays, (id, result) => {
    job.results.set(id, result);
    job.count[result]++;
    timer ||= setTimeout(draw, Math.max(0, LOCAL_RENDER_MS - (Date.now() - drawn)));
  });
  job.run.done.then(() => {
    job.over = true;
    if (localJob !== job) return;
    if (localPage) localPage.tab = null;
    else {
      toast({ kind: "local", label: "Local plays", line: localHeadline(job), sub: job.count.taken > 0 && `${localPlays(job.count.taken)} blocked` });
      localJob = null;
    }
    render();
  });
  Object.assign(localPage, { step: "send", tab: null, at: 0 });
  scroller().scrollTop = 0;
  render();
}

function localHeadline(job) {
  const { sent } = job.count;
  if (job.stopped) return `Stopped after ${localPlays(job.results.size)}`;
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

function boxDoodle() {
  const node = el("span", { class: "local-box" });
  node.innerHTML = BOX_DOODLE;
  return node;
}

function localRow(play, note, cls = "", act = null) {
  const diff = diffName(play.keys, play.version);
  const mods = modList(play.mods);
  return el("li", { class: `local-row ${cls}` },
    el("div", { class: "text" },
      el("span", { class: "title", title: `${play.artist} - ${play.title}` }, play.title),
      el("div", { class: "facts" },
        diff && el("span", {}, diff),
        mods.length > 0 && el("span", { class: "mods" }, mods.map((m) => modBadge(m, { rate: play.rate }))),
        play.accuracy != null && el("span", {}, pct(play.accuracy))),
      note && el("span", { class: "reason" }, note)),
    el("div", { class: "side" }, el("span", { class: "when" }, localDate(play.at)), act));
}

// kept across redraws, so what's typed and the caret stay
function localSearch(p) {
  return (p.field ??= el("input", {
    class: "board-search local-search", type: "search", spellcheck: "false", placeholder: "Search plays", "aria-label": "Search plays",
    oninput: (ev) => {
      p.q = ev.target.value.trim().toLowerCase();
      p.at = 0;
      render();
    },
  }));
}

const localFound = (p, play) => !p.q || `${play.artist} ${play.title} ${play.version}`.toLowerCase().includes(p.q);

function localLeave(p, play) {
  const out = p.out.has(play.id);
  return el("button", {
    class: "link", "aria-label": `${out ? "Put back" : "Leave out"} ${play.title}`,
    onclick: () => {
      if (!p.out.delete(play.id)) p.out.add(play.id);
      render();
    },
  }, out ? "Put back" : "Leave out");
}

function localList(rows, draw) {
  const p = localPage;
  const pages = Math.max(1, Math.ceil(rows.length / LOCAL_ROWS));
  p.at = Math.max(0, Math.min(p.at, pages - 1));
  const from = p.at * LOCAL_ROWS;
  const turn = (by) => () => {
    p.at += by;
    render();
  };
  const shown = rows.slice(from, from + LOCAL_ROWS).map(draw);
  return [
    el("ul", { class: "local-rows" }, shown),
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

function localScan(p) {
  const games = LOCAL_GAMES.filter(([g]) => p.found[g] != null);
  const none = p.plays && !p.plays.length;
  return [
    el("p", { class: "say" }, p.error ?? (none ? "No saved plays found." : "Looking for your plays…")),
    none && el("p", { class: "lead" }, "osu! has no mania plays saved on this computer."),
    !none && el("div", { class: "local-facts" }, games.map(([g, name]) => localFact(name, localPlays(p.found[g])))),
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
      onclick: () => {
        p.peek = open ? null : n.key;
        render();
      },
    }, open ? "Hide" : "See plays"),
    open && el("ul", { class: "local-rows" }, n.plays.slice(0, 4).map((x) => localRow(x))));
}

function localNamesStep(p) {
  const names = localNames(p);
  return [
    el("p", { class: "say" }, "Which of these are you?"),
    el("p", { class: "lead" }, "Some plays here are under other names. Tick only the ones you played under."),
    el("div", { class: "local-cols" },
      el("ul", { class: "local-names local-main" }, names.map((n) => localNameRow(p, n))),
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
  const { go, left } = localSplit(p);
  const tab = p.tab ?? (go.length ? "go" : "left");
  const others = localNames(p).filter((n) => !n.account);
  const mine = [snapshot.connection.username, ...others.filter((n) => p.mine.has(n.key)).map((n) => n.name || "No name")];
  const rows = tab === "left"
    ? left.filter((x) => localFound(p, x.play))
    : go.filter((x) => localFound(p, x)).map((play) => ({ play }));
  const row = ({ play, why }) => localRow(play, why && LOCAL_LEFT[why](play), "", (!why || why === "you") && localLeave(p, play));
  const groups = Object.keys(LOCAL_LEFT_GROUPS).map((why) => [why, left.filter((x) => x.why === why).length]).filter(([, n]) => n);
  return [
    el("p", { class: "say" }, go.length ? `${localPlays(go.length)} to send` : "No plays to send."),
    el("div", { class: "local-cols" },
      el("div", { class: "local-side" },
        el("div", { class: "local-facts" },
          LOCAL_GAMES.map(([g, name]) => [name, go.filter((x) => x.client === g).length]).filter(([, n]) => n).map(([name, n]) => localFact(name, localCount(n))),
          others.length > 0 && el("div", { class: "local-fact" },
            el("span", {}, "Played as ", el("b", {}, mine.join(", "))),
            el("button", { class: "link", onclick: () => { p.step = "names"; render(); } }, "Change"))),
        go.length > 0 && el("p", { class: "caption" }, "Each one goes with its replay and map. It can take a while, and you can keep playing meanwhile."),
        el("div", { class: "local-go" },
          go.length > 0 && el("button", { class: "primary", onclick: () => sendLocal(go) }, `Send ${localPlays(go.length)}`),
          boxDoodle())),
      el("div", { class: "local-main" },
        localTabs([["go", "To send", go.length], ["left", "Left out", left.length]], tab),
        tab === "left" && groups.length > 1 && el("p", { class: "local-why" }, groups.map(([why, n]) => el("span", {}, `${LOCAL_LEFT_GROUPS[why]} `, el("b", {}, localCount(n))))),
        p.plays.length > LOCAL_ROWS && localSearch(p),
        rows.length ? localList(rows, row) : el("p", { class: "caption" }, p.q ? "No plays match." : tab === "left" ? "Nothing is left out." : "Nothing to send."))),
  ];
}

function localBar(job) {
  return el("div", {
    class: `local-bar${job.paused ? " paused" : ""}`, role: "progressbar", "aria-label": "Local plays sent",
    "aria-valuemin": 0, "aria-valuemax": job.plays.size, "aria-valuenow": job.results.size,
  }, el("i", { style: `width: ${(100 * job.results.size) / job.plays.size}%` }));
}

// the plays stay in the order they go and are marked where they are, so nothing moves while it sends
function localSending() {
  const job = localJob;
  const { count } = job;
  const rest = job.plays.size - job.results.size;
  const tab = localPage.tab ?? (job.over && count.taken ? "taken" : "all");
  const tabs = [["all", "All", job.plays.size], ["taken", "Blocked", count.taken], ["failed", "Not sent", count.failed]].filter(([key, , n]) => key === "all" || n);
  const rows = [...job.plays.values()].filter((x) => tab === "all" || job.results.get(x.id) === tab);
  const row = (play) => {
    const result = job.results.get(play.id);
    return localRow(play, tab !== "all" && LOCAL_RESULTS[result], result, tab === "all" && el("span", { class: "mark" }, LOCAL_MARKS[result]));
  };
  const profile = job.over && snapshot.connection.username && `${snapshot.connection.origin}/player/${encodeURIComponent(snapshot.connection.username)}`;
  const fact = (key, label, cls) => (!job.over || count[key] > 0) && localFact(label, localCount(count[key]), count[key] ? cls : "");
  return [
    el("p", { class: "say" }, job.over ? `${localHeadline(job)}.` : job.paused ? "Paused" : "Sending your plays"),
    !job.over && el("p", { class: "lead" }, "You can leave this page and keep playing. Plays you finish now go first."),
    el("div", { class: "local-cols" },
      el("div", { class: "local-side" },
        !job.over && [
          localBar(job),
          el("p", { class: "local-left" }, el("b", {}, `${localCount(job.results.size)} of ${localCount(job.plays.size)}`)),
        ],
        el("div", { class: "local-facts" },
          fact("sent", "Sent", "good"),
          fact("already", "Already tracked", ""),
          fact("taken", "Blocked", "bad"),
          fact("failed", "Couldn't be sent", "warn"),
          job.stopped && localFact("Not sent yet", localCount(rest))),
        el("div", { class: "local-go" },
          job.over
            ? job.stopped
              ? el("button", { class: "key go", onclick: () => { localJob = null; openLocal(localPage.from); } }, "Start again")
              : profile && el("a", { class: "link", href: profile, target: "_blank", rel: "noreferrer" }, "Your profile on Mania Tracker")
            : [
                el("button", {
                  class: `key${job.paused ? " go" : ""}`,
                  onclick: () => {
                    job.paused = !job.paused;
                    job.run[job.paused ? "pause" : "resume"]();
                    render();
                  },
                }, job.paused ? "Resume" : "Pause"),
                el("button", { class: "link", onclick: () => { job.stopped = true; job.run.stop(); } }, "Stop"),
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
      el("button", { class: "link back", onclick: closeLocal }, p.from === "plays" ? "Back to plays" : "Back to settings")),
    p.step === "send" ? localSending() : !p.plays?.length ? localScan(p) : p.step === "names" ? localNamesStep(p) : localReview(p));
}

function localSetting() {
  if (!localSource) return null;
  return el("div", { class: "setting" },
    el("div", { class: "text" },
      el("span", { class: "title" }, "Local plays"),
      el("span", { class: "line" }, localRunning()
        ? `${localCount(localJob.results.size)} of ${localCount(localJob.plays.size)} sent.`
        : "Sends the plays osu! already has saved on this computer.")),
    el("button", { class: "key go", onclick: () => openLocal() }, localRunning() ? "Open" : "Find them"));
}

// on the empty plays page
function localInvite() {
  if (!localSource || !snapshot.connection.username || localRunning()) return null;
  return el("p", { class: "local-invite" }, el("button", { class: "link", onclick: () => openLocal("plays") }, "Send the plays already on this computer"));
}

// over the plays while local ones are still going
function localStrip() {
  if (!localRunning()) return null;
  return el("button", { class: "local-strip", onclick: () => openLocal("plays") },
    el("span", { class: "title" }, localJob.paused ? "Local plays paused" : "Sending local plays"),
    el("span", { class: "count" }, `${localCount(localJob.results.size)} of ${localCount(localJob.plays.size)}`),
    localBar(localJob));
}
