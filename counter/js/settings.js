const PRESENCE_NOTES = {
  off: "Shows what you're playing on your profile.",
  unsupported: "Mania Tracker doesn't support this yet.",
  needs_reconnect: "Mania Tracker needs your OK first.",
  sharing: "Shows what you're playing on your profile.",
  paused: "Shows what you're playing on your profile once osu! is open.",
};

const WATCH_NOTES = {
  unsupported: "Mania Tracker doesn't support this yet.",
  needs_reconnect: "Connect again to give Mania Tracker your OK.",
};

function watchNote(l) {
  if (l.status === "error") return l.message;
  if (l.status === "live" && l.viewers > 0) return `${l.viewers} spectating now.`;
  return WATCH_NOTES[l.status] ?? "Streams your plays on Mania Tracker for anyone to spectate.";
}

// cached so the page opens in the right color before the helper answers
const DEFAULT_THEME = { hue: 333, sat: 100 };
const THEME_KEY = "mania-bridge-theme";
const PRESET_HUES = [
  [333, "Pink"], [355, "Rose"], [15, "Red"], [30, "Orange"], [50, "Amber"], [95, "Lime"],
  [140, "Green"], [170, "Teal"], [200, "Cyan"], [225, "Blue"], [260, "Indigo"], [290, "Purple"],
];
const RAINBOW = "linear-gradient(to right, hsl(0,95%,55%), hsl(30,95%,55%), hsl(60,95%,50%), hsl(120,70%,45%), hsl(170,75%,45%), hsl(200,85%,50%), hsl(240,90%,60%), hsl(280,80%,55%), hsl(320,90%,55%), hsl(360,95%,55%))";

// don't re-render under a held slider, snapshots wait for the release
let themeDraft = null;
let renderWaiting = false;

// keep: remembered for the next start, which a game's own colors aren't
function applyTheme({ hue, sat }, keep = true) {
  // the way round the color wheel that's shorter from where it is, so a fade doesn't pass through
  // every color between. hsl() takes any hue
  const now = parseFloat(document.documentElement.style.getPropertyValue("--hue"));
  const shown = Number.isFinite(now) ? now + ((((hue - now) % 360) + 540) % 360) - 180 : hue;
  document.documentElement.style.setProperty("--hue", shown);
  document.documentElement.style.setProperty("--sat", sat / 100);
  if (keep) try { localStorage.setItem(THEME_KEY, JSON.stringify({ hue, sat })); } catch {}
}

function keptTheme() {
  try { return JSON.parse(localStorage.getItem(THEME_KEY)) ?? DEFAULT_THEME; } catch { return DEFAULT_THEME; }
}

function isDefaultTheme({ hue, sat }) {
  return hue === DEFAULT_THEME.hue && sat === DEFAULT_THEME.sat;
}

function pickTheme(theme) {
  if (busy) return;
  // so the next redraw doesn't flash the old value
  snapshot.theme = theme;
  applyTheme(theme);
  action(`theme/${theme.hue}/${theme.sat}`);
}

function themeStrip(label, key, max, gradient) {
  const theme = snapshot.theme;
  const send = (e) => {
    themeDraft = null;
    renderWaiting = false;
    pickTheme({ ...theme, [key]: Number(e.target.value) });
  };
  // no change event if it didn't move. setTimeout so a change event goes first
  const release = () => setTimeout(() => {
    if (!themeDraft) return;
    themeDraft = null;
    if (renderWaiting) {
      renderWaiting = false;
      render();
    }
  });
  return el("input", {
    type: "range", class: "strip", min: 0, max, value: theme[key], "aria-label": label, disabled: slow,
    style: `--track: ${gradient}`,
    onpointerdown: () => (themeDraft = { ...theme }),
    oninput: (e) => {
      themeDraft = { ...(themeDraft ?? theme), [key]: Number(e.target.value) };
      applyTheme(themeDraft);
    },
    onchange: send,
    onpointerup: release,
    onpointercancel: release,
  });
}

function themeSetting() {
  const theme = snapshot.theme ?? DEFAULT_THEME;
  return el("div", { class: "setting theme" },
    el("div", { class: "text" },
      el("span", { class: "title" }, "Theme color"),
      etternaShown(snapshot.reader) && el("span", { class: "line" }, "Etterna purple while Etterna is open."),
      el("div", { class: "swatches" }, PRESET_HUES.map(([hue, name]) => el("button", {
        class: `swatch${hue === theme.hue ? " on" : ""}`, title: name, "aria-label": name,
        "aria-pressed": String(hue === theme.hue), disabled: slow,
        style: `background: hsl(${hue}, ${theme.sat}%, 65%)`,
        onclick: () => pickTheme({ ...theme, hue }),
      }))),
      themeStrip("Theme hue", "hue", 359, RAINBOW),
      themeStrip("Theme saturation", "sat", 100,
        `linear-gradient(to right, hsl(${theme.hue},0%,2%), hsl(${theme.hue},3%,8%) 22%, hsl(${theme.hue},18%,18%) 48%, hsl(${theme.hue},55%,56%) 76%, hsl(${theme.hue},100%,70%))`)),
    el("button", { class: "link reset", disabled: slow || isDefaultTheme(theme), onclick: () => pickTheme(DEFAULT_THEME) }, "Reset"));
}

function getUpdate() {
  action(snapshot.update.install ? "update/install" : "update/download");
}

// what the last press of the button came to: "checking", "latest" or "failed"
let updateCheck = null;

async function checkUpdate() {
  updateCheck = "checking";
  render();
  try {
    const res = await fetch(`${BRIDGE}/update/check`, { method: "POST" });
    if (!res.ok) throw new Error(res.status);
    snapshot = await res.json();
    updateCheck = "latest";
  } catch {
    updateCheck = "failed";
  }
  render();
}

function updateLink() {
  const u = snapshot.update;
  if (u) return !u.step && el("button", { class: "link", disabled: slow, onclick: getUpdate }, `${u.install ? "Update to" : "Get"} ${u.version}`);
  if (updateCheck === "checking") return el("span", { role: "status" }, "Checking…");
  if (updateCheck === "latest") return el("span", { role: "status" }, "Up to date");
  return el("button", { class: "link", onclick: checkUpdate }, updateCheck === "failed" ? "Couldn't check, try again" : "Check for updates");
}

function update() {
  const u = snapshot.update;
  if (!u || (u.dismissed && !u.step)) return null;
  const version = el("b", {}, u.version);
  if (u.step === "downloading" || u.step === "installing") {
    return el("div", { class: "pinned" },
      el("p", {}, u.step === "installing"
        ? ["Installing ", version, ". It opens again in a moment."]
        : ["Downloading ", version, u.percent != null ? ` · ${u.percent}%` : "", "…"]),
      el("i", { class: "spinner", style: `animation-delay: -${Date.now() % SPIN_MS}ms` }));
  }
  if (u.step === "failed") {
    return el("div", { class: "pinned failed" },
      el("p", {}, "Couldn't update to ", version, ". ", el("span", { class: "why" }, u.error)),
      el("button", { class: "key go", disabled: slow, onclick: () => action("update/install") }, "Try again"),
      el("button", { class: "link", disabled: slow, onclick: () => action("update/download") }, "Download"));
  }
  const changes = NOTE_KINDS.flatMap(([kind]) => (u.changes ?? []).filter((c) => c.kind === kind));
  return el("div", { class: "pinned news" },
    el("p", {}, "Hashi ", version, " is out."),
    changes.length > 0 && el("ul", { class: "changes" }, changes.map((c) => change(c))),
    el("div", { class: "row" },
      el("button", { class: "key go", disabled: slow, onclick: getUpdate }, u.install ? "Update" : "Download"),
      el("button", { class: "link", disabled: slow, onclick: () => action("update/later") }, "Later"),
      el("a", { class: "link page", href: u.page, target: "_blank", rel: "noreferrer" }, "Release on GitHub")));
}

let settingsOpen = false;
let settingsTab = "account";

const UI_SCALE_MIN = 80;
const UI_SCALE_MAX = 150;

const UI_SCALE_STEP = 5;
// kept across redraws, so one mid-drag doesn't drop it
let uiScale = null;

function uiScaleSetting() {
  const u = (uiScale ??= uiScaleSlider());
  if (!u.dragging) u.show(snapshot.uiScale);
  else requestAnimationFrame(u.hold);
  u.reset.disabled = slow || snapshot.uiScale === 100;
  return el("div", { class: "setting" },
    el("div", { class: "text" },
      el("span", { class: "title" }, "Size"),
      el("span", { class: "line" }, "Makes everything in this window bigger or smaller.")),
    el("div", { class: "ui-scale-control" }, u.slider, u.value, u.reset));
}

// The window zooms as it's dragged. The page scrolls meanwhile to keep the slider at the height it
// was on the screen, as far as it can scroll
function uiScaleSlider() {
  const clamp = (v) => Math.min(UI_SCALE_MAX, Math.max(UI_SCALE_MIN, Math.round(v / UI_SCALE_STEP) * UI_SCALE_STEP));
  const u = { dragging: false, sent: null };
  u.value = el("b", { class: "ui-scale-value" });
  u.slider = el("input", {
    type: "range", class: "skin-seek-bar ui-scale", min: UI_SCALE_MIN, max: UI_SCALE_MAX, step: UI_SCALE_STEP, "aria-label": "Size",
    // the arrow keys
    oninput: (ev) => live(Number(ev.target.value)),
    onchange: (ev) => action(`ui-scale/${ev.target.value}`),
  });
  u.reset = el("button", { class: "link reset", onclick: () => action("ui-scale/100") }, "Reset");
  // where the slider was when the drag began, in the window's own pixels, and the window's width in them
  let held = null;
  const zoom = () => held.wide / innerWidth;
  u.hold = () => {
    const r = u.slider.getBoundingClientRect();
    if (!held || !r.width) return;
    const main = u.slider.closest("main");
    const scroller = main && main.scrollHeight > main.clientHeight ? main : document.scrollingElement;
    if (scroller) scroller.scrollTop += r.top - held.top / zoom();
  };
  u.show = (p) => {
    u.slider.value = p;
    u.value.textContent = `${p}%`;
    u.slider.style.setProperty("--at", `${((p - UI_SCALE_MIN) / (UI_SCALE_MAX - UI_SCALE_MIN)) * 100}%`);
  };
  const live = (p) => {
    u.show(p);
    if (p === u.sent) return;
    u.sent = p;
    fetch(`${BRIDGE}/ui-scale-live/${p}`, { method: "POST" }).catch(() => {});
  };
  u.slider.addEventListener("pointerdown", (ev) => {
    if (ev.button !== 0) return;
    ev.preventDefault();
    u.slider.focus();
    const z0 = snapshot.uiScale / 100;
    // the window's width in its own pixels stays as it is, so the zoom now is that over the page's width
    const r = u.slider.getBoundingClientRect();
    held = { wide: innerWidth * z0, left: r.left * z0, top: r.top * z0, width: r.width * z0 };
    const at = (e) => clamp(UI_SCALE_MIN + ((e.clientX * zoom() - held.left) / held.width) * (UI_SCALE_MAX - UI_SCALE_MIN));
    u.dragging = true;
    u.sent = snapshot.uiScale;
    const move = (e) => live(at(e));
    const up = () => {
      removeEventListener("pointermove", move);
      removeEventListener("pointerup", up);
      removeEventListener("pointercancel", up);
      removeEventListener("resize", u.hold);
      u.dragging = false;
      held = null;
      action(`ui-scale/${u.slider.value}`);
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
    addEventListener("pointercancel", up);
    // a zoom shows up as the page's width changing
    addEventListener("resize", u.hold);
    move(ev);
  });
  return u;
}

function songsSetting() {
  const s = snapshot.songs;
  return el("div", { class: "setting" },
    el("div", { class: "text" },
      el("span", { class: "title" }, "osu! Songs folder"),
      el("span", { class: "line path" }, s.path),
      s.missing && el("span", { class: "line warn" }, "This folder isn't there.")),
    s.picked && el("button", { class: "link reset", disabled: slow, onclick: () => action("songs-dir/reset") }, "Reset"),
    el("button", { class: "key go", disabled: slow, onclick: () => action("songs-dir/pick") }, "Change"));
}

function toggle(title, on, path, note, cls = "") {
  return el("div", { class: `setting${cls}` },
    el("div", { class: "text" },
      el("span", { class: "title" }, title),
      note && el("span", { class: "line" }, note)),
    switchButton(on, title, () => action(`${path}/${on ? "off" : "on"}`), slow));
}

function sharing() {
  const p = snapshot.presence;
  const plays = snapshot.sendPlays;
  const live = p.enabled;
  const liveAvailable = p.status !== "unsupported";
  const liveNote = p.status === "error" ? p.message : PRESENCE_NOTES[p.status];
  const choice = (sendPlays, shareLive) => (sendPlays ? (shareLive ? "both" : "plays") : shareLive ? "live" : "none");
  const row = (title, on, can, next, line, cls) => el("div", { class: `setting${cls}` },
    el("div", { class: "text" },
      el("span", { class: "title" }, title),
      line && el("span", { class: "line" }, line)),
    switchButton(on, title, () => action(`sharing/${next}`), slow || (!on && !can)));
  const l = snapshot.live;
  return [
    row("Send my plays", plays, true, choice(!plays, live), !plays && "Off. The maps you finish stay here, and can still be sent for 3 days.", ""),
    row("Rich presence on Mania Tracker", live, liveAvailable, choice(plays, !live),
      live ? liveNote : p.status === "unsupported" && liveNote, live ? ` is-${p.status}` : ""),
    l && el("div", { class: `setting${l.enabled ? ` is-${l.status}` : ""}` },
      el("div", { class: "text" },
        el("span", { class: "title" }, "Liveplay mode"),
        el("span", { class: "line" }, watchNote(l))),
      l.enabled && l.status === "needs_reconnect"
        ? el("button", { class: "key go", disabled: slow, onclick: () => action("connect") }, "Connect again")
        : switchButton(l.enabled, "Liveplay mode", () => action(`live/${l.enabled ? "off" : "on"}`), slow || (!l.enabled && l.status === "unsupported"))),
  ];
}

// asked before disconnecting while local plays go: the ones already up are left behind with the connection
let leaving = false;

function accountSetting(c, host, reconnect) {
  const ask = leaving && !reconnect && localRunning();
  const leave = (on) => () => {
    leaving = on;
    render();
  };
  const disconnect = () => {
    leaving = false;
    action("disconnect");
  };
  return el("div", { class: `setting${ask ? " leaving" : ""}` },
    el("div", { class: "text" },
      el("span", { class: "title" }, "Connected as ", c.username),
      ask ? el("span", { class: "line warn", role: "alert" }, "Your local plays are still being sent.") : host && el("span", { class: "line" }, host)),
    // staying is the one under the cursor, so a double click on Disconnect doesn't go through
    ask
      ? el("div", { class: "leave" },
          el("button", { class: "link", disabled: slow, onclick: disconnect }, "Disconnect anyway"),
          el("button", { class: "key", onclick: leave(false) }, "Stay connected"))
      : reconnect
        ? el("button", { class: "key go", disabled: slow, onclick: () => action("connect") }, "Connect again")
        : el("button", { class: "key danger", disabled: slow, onclick: localRunning() ? leave(true) : disconnect }, "Disconnect"));
}

function settings(c, host, reconnect) {
  const computer = [
    snapshot.autostart != null && toggle("Open Hashi on startup", snapshot.autostart, "autostart"),
    snapshot.startInTray != null && toggle("Start in the tray", snapshot.startInTray, "start-in-tray"),
    snapshot.onTop != null && toggle("Always on top", snapshot.onTop, "on-top", "The window stays above other windows."),
    snapshot.uiScale != null && uiScaleSetting(),
    snapshot.songs && songsSetting(),
  ].filter(Boolean);
  const etterna = etternaSetting();
  // each page in two parts, side by side in a wide window
  const pages = {
    account: () => c.username
      ? [sharing(), [
          localSetting(),
          accountSetting(c, host, reconnect),
        ]]
      : [el("div", { class: "setting" },
          el("div", { class: "text" },
            el("span", { class: "title" }, "Not connected"),
            el("span", { class: "line" }, "Plays aren't sent.")),
          el("button", { class: "key go", disabled: slow, onclick: () => action("connect") }, "Connect"))],
    app: () => [computer.slice(0, 3), [computer.slice(3), etterna]],
    look: () => [[
      snapshot.showDans != null && toggle("Show dans", snapshot.showDans, "show-dans", "The dan next to a map's rating."),
      snapshot.analysis != null && toggle("Analysis", snapshot.analysis, "analysis",
        "Reads your replays for each play's analysis, goals and your profile."),
      snapshot.analysis && snapshot.thumb && el("div", { class: "setting sub" },
        el("div", { class: "text" },
          el("span", { class: "title" }, "Thumb on the middle key"),
          el("span", { class: "line" }, "Which hand it counts for in an analysis of 5K, 7K or 9K.")),
        el("div", { class: "segs" }, ["left", "right"].map((side) => el("button", {
          class: `seg${snapshot.thumb === side ? " on" : ""}`,
          "aria-pressed": String(snapshot.thumb === side),
          disabled: slow,
          onclick: () => snapshot.thumb !== side && action(`thumb/${side}`),
        }, side === "left" ? "Left" : "Right")))),
    ], snapshot.theme && themeSetting()],
    stream: streamSection,
  };
  const tabs = [["account", "Account"], (computer.length > 0 || etterna) && ["app", "App"], ["look", "Look"], ["stream", "Stream"]].filter(Boolean);
  if (!tabs.some(([key]) => key === settingsTab)) settingsTab = "account";
  return el("div", { class: `settings tabbed${settingsTab === "account" && !c.supporter ? " boat" : ""}` },
    el("div", { class: "head" },
      el("p", { class: "say" }, "Settings"),
      el("button", { class: "link back", onclick: toggleSettings }, "Back to plays")),
    unsaved && el("p", { class: "status bad" }, unsaved),
    settingsSigns(tabs, settingsTab, (key) => {
      settingsTab = key;
      leaving = false;
      render();
    }),
    el("div", { class: "setting-cols" }, pages[settingsTab]().map((part) => [part].flat(Infinity).filter(Boolean)).filter((part) => part.length).map((part) => el("div", {}, part))),
    el("p", { class: "about" },
      el("span", {}, `Hashi ${snapshot.version}`),
      updateLink(),
      shownNotes().length > 0 && el("button", { class: "link", onclick: openNotes }, "What's new"),
      snapshot.reports !== false && el("button", { class: "link", onclick: openReport }, "Report a problem"),
      el("a", { class: "link", href: "https://github.com/aleju03/hashi", target: "_blank", rel: "noreferrer" }, "GitHub")));
}

function toggleSettings() {
  settingsOpen = !settingsOpen;
  leaving = false;
  ettPage = null;
  dropLocal();
  if (settingsOpen) {
    settingsTab = "account";
    if (updateCheck !== "checking") updateCheck = null;
    loadEtterna();
    goalsOpen = false;
    notesOpen = reportOpen = false;
    analysis = maker = null;
    dropTrainer();
    dropCutter();
    skinPage = profilePage = null;
    board = null;
    clearTimeout(boardTimer);
  }
  render();
}
