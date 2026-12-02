// Etterna set up from an osu! skin: its notes, the playfield where the skin has it, its judgements
// and combo, osu!'s keys and scroll speed. Opened from the settings, and drawn in their place
let ettInfo = null;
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
  ettPage = { skin: null, speed: null, q: "", busy: false, done: null, error: null };
  render();
  loadEtterna();
}

function closeEtterna() {
  ettPage = null;
  render();
}

const ettSkin = (id) => ettInfo?.skins.find((s) => s.id === id);

function ettPick(p, s) {
  p.skin = s.id;
  // the speed of the osu! the skin is from, until one is chosen here
  if (!p.speedSet) p.speed = ettInfo.speeds[s.client] ?? p.speed ?? stored(SKIN_SPEED, 24);
  p.done = p.error = null;
  render();
}

function ettSpeed(p, by) {
  p.speed = Math.max(SKIN_SPEED_MIN, Math.min(SKIN_SPEED_MAX, (p.speed ?? 24) + by));
  p.speedSet = true;
  p.done = null;
  render();
}

async function ettSetUp() {
  const p = ettPage;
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
    ? "Set up. Etterna shows it after a restart."
    : d.running ? "Set up. Etterna shows it from the next song." : "Set up for the next time Etterna starts."];
  for (const k of d.keys ?? []) {
    if (!k.kept.length) continue;
    const cols = k.kept.length > 1 ? `columns ${k.kept.join(", ")} keep` : `column ${k.kept[0]} keeps`;
    lines.push(`In ${k.keys}K, ${cols} Etterna's key: osu!'s doesn't work in Etterna.`);
  }
  return lines.map((l, i) => el("p", { class: `status${i ? " warn" : " good"}` }, l));
}

function etternaView() {
  const p = ettPage;
  const info = ettInfo;
  const head = el("div", { class: "head" },
    el("p", { class: "say" }, "Etterna"),
    el("button", { class: "link back", onclick: closeEtterna }, "Back to settings"));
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
    el("div", { class: "ett-cols" },
      el("div", { class: "ett-side" },
        el("p", { class: "group" }, "Skin"),
        el("p", { class: `ett-picked${picked ? "" : " none"}` }, picked ? picked.name : "Pick one below."),
        el("p", { class: "group" }, "Scroll speed"),
        el("div", { class: "segs" },
          el("button", { class: "seg", disabled: p.speed == null || p.speed <= SKIN_SPEED_MIN, "aria-label": "Slower", onclick: () => ettSpeed(p, -1) }, "−"),
          el("span", { class: "skin-scroll" }, p.speed == null ? "Speed" : `Speed ${p.speed}`),
          el("button", { class: "seg", disabled: p.speed == null || p.speed >= SKIN_SPEED_MAX, "aria-label": "Faster", onclick: () => ettSpeed(p, 1) }, "+")),
        el("button", {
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
        el("span", { class: "line" }, picked ? `${picked.name}, speed ${ettInfo.picked.speed}` : "Skin, keys and scroll speed.")),
      el("button", { class: "key go", onclick: openEtterna }, picked ? "Change" : "Set up")),
  ];
}
