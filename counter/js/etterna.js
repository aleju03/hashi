// Etterna set up from an osu! skin: its notes, the playfield where the skin has it, its judgements
// and combo, osu!'s keys and scroll speed. Opened from the settings, and drawn in their place
let ettInfo = null;
// Etterna's purple, #9654fd
const ETTERNA_THEME = { hue: 263, sat: 100 };
let ettPage = null;

async function loadEtterna() {
  try {
    ettInfo = await (await fetch(`${BRIDGE}/etterna`)).json();
  } catch {
    ettInfo = null;
  }
  const p = ettPage;
  if (p && ettInfo?.found) {
    p.info = true;
    const picked = ettInfo.picked;
    if (p.skin == null && picked && ettInfo.skins.some((s) => s.id === picked.skin)) p.skin = picked.skin;
    if (p.speed == null && picked) p.speed = picked.speed;
  }
  render();
}

function openEtterna() {
  settingsTab = "app";
  ettPage = { skin: null, speed: null, q: "", busy: false, done: null, error: null };
  render();
  loadEtterna();
}

function closeEtterna() {
  const fromSkin = ettPage?.fromSkin;
  ettPage = null;
  if (fromSkin) return openSkin(null, true);
  render();
}

const ettSkin = (id) => ettInfo?.skins.find((s) => s.id === id);

// set up while Etterna was open without the noteskin: it shows once Etterna restarts
const ettRestart = () => !!snapshot?.reader?.etterna?.restart;

// once Etterna is set up, what's picked here goes to it straight away; the first time takes the button
const ettLive = () => !!ettInfo?.picked;

function ettPick(p, s) {
  // the skin already picked sets it all up again
  if (p.skin === s.id) {
    if (ettLive()) ettSetUp();
    return;
  }
  p.skin = s.id;
  // the speed of the osu! the skin is from, until one is chosen here
  if (!p.speedSet) p.speed = ettInfo.speeds[s.client] ?? p.speed ?? stored(SKIN_SPEED, 24);
  p.done = p.error = null;
  if (ettLive()) ettSetUp();
  render();
}

function ettSpeed(p, by) {
  p.speed = Math.max(SKIN_SPEED_MIN, Math.min(SKIN_SPEED_MAX, (p.speed ?? 24) + by));
  p.speedSet = true;
  p.done = null;
  // a few clicks in a row go over as one
  clearTimeout(p.speedTimer);
  if (ettLive()) p.speedTimer = setTimeout(() => ettPage === p && ettSetUp(), 700);
  render();
}

async function ettSetUp() {
  const p = ettPage;
  // a pick while one is going over goes after it
  if (p.busy) {
    p.again = true;
    return;
  }
  p.busy = true;
  p.done = p.error = null;
  render();
  try {
    const res = await fetch(`${BRIDGE}/etterna/apply?${new URLSearchParams({ skin: p.skin, speed: p.speed })}`, { method: "POST" });
    const body = await res.json().catch(() => ({}));
    if (res.ok) p.done = body;
    else p.error = body.error ?? "Etterna couldn't be set up.";
  } catch {
    p.error = "Lost Hashi's helper.";
  }
  p.busy = false;
  if (p.again && ettPage === p) {
    p.again = false;
    return ettSetUp();
  }
  if (ettPage === p) loadEtterna();
}

// kept across redraws, which take it out of the page and its focus with it, so it's given back
function ettSearch(p) {
  const input = (p.field ??= el("input", {
    class: "board-search ett-search", type: "search", spellcheck: "false", placeholder: "Search skins", "aria-label": "Search skins",
    onfocus: () => (p.typing = true),
    onblur: () => setTimeout(() => document.activeElement !== p.field && (p.typing = false), 0),
    oninput: (ev) => {
      p.q = ev.target.value.trim().toLowerCase();
      render();
    },
  }));
  if (p.typing) requestAnimationFrame(() => input.isConnected && document.activeElement !== input && input.focus());
  return input;
}

function ettDone(d) {
  const lines = [d.restart
    ? "Set up. Restart Etterna to see it."
    : d.running ? "Set up. Etterna shows it from the next song." : "Set up for the next time Etterna starts."];
  const kept = (d.keys ?? []).filter((k) => k.kept.length);
  if (kept.length) {
    const parts = kept.map((k) => `${k.kept.join(", ")} in ${k.keys}K`);
    const list = parts.length > 1 ? `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}` : parts[0];
    const many = kept.length > 1 || kept[0].kept.length > 1;
    const typed = [...new Set(kept.map((k) => k.typed).filter(Boolean))];
    const why = typed.length
      ? `osu!'s types ${typed.join(" and ")} on this keyboard, and Etterna can't read ${typed.length > 1 ? "those" : "it"}.`
      : "osu!'s doesn't work in Etterna.";
    lines.push(`${many ? "Columns" : "Column"} ${list} ${many ? "keep" : "keeps"} Etterna's key: ${why}`);
  }
  return lines.map((l, i) => el("p", { class: `status${i ? " warn" : " good"}` }, l));
}

function etternaView() {
  const p = ettPage;
  const info = ettInfo;
  const head = el("div", { class: "head" },
    el("p", { class: "say" }, "Etterna"),
    el("button", { class: "link back", onclick: closeEtterna }, p.fromSkin ? "Back to the skin editor" : "Back to settings"));
  if (!info) return el("div", { class: "settings ett" }, head, el("p", { class: "caption" }, "Looking for Etterna…"));
  if (!info.found) return el("div", { class: "settings ett" }, head, el("p", { class: "status warn" }, "Etterna isn't installed here."));
  const picked = ettSkin(p.skin);
  // stable's and lazer's apart, opening on the picked skin's
  const games = [["stable", "osu!stable"], ["lazer", "osu!lazer"]].filter(([g]) => info.skins.some((s) => s.client === g));
  const game = games.some(([g]) => g === p.game) ? p.game : picked?.client ?? games.at(-1)?.[0];
  const ofGame = info.skins.filter((s) => s.client === game);
  const shown = ofGame.filter((s) => !p.q || s.name.toLowerCase().includes(p.q));
  return el("div", { class: "settings ett" },
    head,
    el("p", { class: "lead" }, "Your osu! skin, keys and scroll speed in Etterna."),
    info.why && el("p", { class: "status warn" }, info.why),
    snapshot.reader.etterna?.update && el("p", { class: "status warn" },
      `This Etterna is older than ${snapshot.reader.etterna.update}, so maps cut here only show after Ctrl+Q at song select. Update when you can.`),
    el("div", { class: "ett-cols" },
      el("div", { class: "ett-side" },
        el("p", { class: "group" }, "Skin"),
        el("div", { class: "ett-picked-row" },
          el("p", { class: `ett-picked${picked ? "" : " none"}` }, picked ? picked.name : "Pick one below."),
          // changes go over by themselves once it's set up; this is for when Etterna didn't take one
          ettLive() && picked && el("button", { class: "link", disabled: p.busy || p.speed == null || !!info.why, onclick: ettSetUp }, "Set up again")),
        el("p", { class: "group" }, "Scroll speed"),
        el("div", { class: "segs" },
          el("button", { class: "seg", disabled: p.speed == null || p.speed <= SKIN_SPEED_MIN, "aria-label": "Slower", onclick: () => ettSpeed(p, -1) }, "−"),
          el("span", { class: "skin-scroll" }, p.speed == null ? "Speed" : `Speed ${p.speed}`),
          el("button", { class: "seg", disabled: p.speed == null || p.speed >= SKIN_SPEED_MAX, "aria-label": "Faster", onclick: () => ettSpeed(p, 1) }, "+")),
        ettLive()
          ? p.busy && el("p", { class: "status" }, "Sending it to Etterna…")
          : el("button", {
            class: "key go ett-go",
            disabled: !picked || p.speed == null || p.busy || !!info.why,
            onclick: ettSetUp,
          }, p.busy ? "Setting up…" : "Set up Etterna"),
        p.error && el("p", { class: "status bad" }, p.error),
        p.done && ettDone(p.done)),
      el("div", { class: "ett-skins" },
        el("p", { class: "group" }, "Your osu! skins"),
        games.length > 1 && el("div", { class: "ett-games" }, segs(games, game, (g) => {
          p.game = g;
          render();
        }, "Game")),
        ofGame.length > 8 && ettSearch(p),
        info.skins.length === 0
          ? el("p", { class: "caption" }, "No osu! skins found.")
          : el("div", { class: "ett-list" }, shown.map((s) => el("button", {
            class: `ett-skin${s.id === p.skin ? " on" : ""}`,
            "aria-pressed": String(s.id === p.skin),
            onclick: () => ettPick(p, s),
          }, el("span", { class: "name" }, s.name)))))));
}

// the row in the settings, once Etterna is found
function etternaSetting() {
  if (!ettInfo?.found) return null;
  const picked = ettInfo.picked && ettSkin(ettInfo.picked.skin);
  return [
    el("p", { class: "group" }, "Etterna"),
    el("div", { class: "setting" },
      el("div", { class: "text" },
        el("span", { class: "title" }, "Play with your osu! setup"),
        ettRestart()
          ? el("span", { class: "line warn" }, "Restart Etterna to finish setting it up.")
          : el("span", { class: "line" }, picked ? `${picked.name}, speed ${ettInfo.picked.speed}` : "Skin, keys and scroll speed.")),
      picked && el("button", { class: "link", onclick: () => openSkin(null, true) }, "Edit the skin"),
      el("button", { class: "key go", onclick: openEtterna }, picked ? "Change" : "Set up")),
  ];
}

// Etterna when it's the game being played, or osu! isn't open
function etternaShown(reader) {
  const e = reader?.etterna;
  return !!e && (!reader.osu || e.screen === "play" || e.screen === "loading");
}

// the chart selected in Etterna, as the card under the status line shows an osu! map
function etternaMap() {
  const e = snapshot.reader.etterna;
  if (!e || e.unread || !e.title || !e.chart) return null;
  return { ett: true, chart: e.chart, title: e.title, artist: e.artist, keys: e.keys, version: e.difficulty, rate: e.rate ?? 1 };
}

// Etterna mode's doodle: a step arrow with an E on it, on the header's line
// the wobble drawn into the lines: a filter on it painted unevenly as the header redraws
const STEP_ARROW = `<path class="arrow" d="M15 2.2Q21.6 8.3 28 15.2q1 2.4-1.6 2.4Q24 17.3 21.1 17.6Q20.8 22.8 21.1 28q-.1 2.1-2.1 2Q15 30.3 11 29.9q-2-.1-1.9-2.1Q9.3 22.7 8.9 17.5Q6 17.8 3.5 17.4Q.9 17.5 2.1 14.9Q8.4 8.5 15 2.2z"/>
  <path class="mark" d="M18.2 11.2q-2.8-.3-5.6.1q-.2 5.4.1 10.9q2.8.3 5.8-.1M12.8 16.6q2-.2 4.3 0"/>`;

let stepArrowNode;

function stepArrow() {
  if (!stepArrowNode) {
    stepArrowNode = el("span", { class: "step-arrow" });
    stepArrowNode.innerHTML = `<svg viewBox="0 0 30 32" width="34" height="36" aria-hidden="true">${STEP_ARROW}</svg>`;
  }
  return stepArrowNode;
}

// the restart a setup waits on, as a toast until it's dismissed or Etterna restarts
let ettToastNode = null;
let ettToastFor = false;
let ettToastClosed = false;

function ettToast() {
  const want = !OVERLAY && ettRestart();
  if (want && !ettToastFor) ettToastClosed = false;
  ettToastFor = want;
  if (!want || ettToastClosed) {
    ettToastNode?.remove();
    ettToastNode = null;
    return;
  }
  if (ettToastNode?.isConnected) return;
  const icon = el("span", { class: "toast-icon" });
  icon.innerHTML = `<svg viewBox="0 0 30 32" width="26" height="28" aria-hidden="true">${STEP_ARROW}</svg>`;
  ettToastNode = toast({
    kind: "etterna-restart", icon, label: "Etterna",
    line: "Restart Etterna to finish setting up",
    sub: "After that, changes show from the next song.",
    onclose: () => (ettToastClosed = true),
  }, 0);
}
