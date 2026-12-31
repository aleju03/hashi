// kind: spin, done, wait, fail, off
function playStatus(p) {
  const r = p.receipt;
  const retryAt = p.retryAt && `Trying again at ${time(new Date(p.retryAt).toISOString())}`;
  if (p.phase === "practice") return { kind: "done", label: "Practice", detail: "Kept here, not sent" };
  if (p.phase === "kept") return { kind: "off", label: "Not sent", detail: "Sending plays was off." };
  if (p.onHold) return { kind: "wait", label: "On hold", detail: "Not sent until you send it." };
  if (!snapshot.sendPlays && p.phase === "send") return { kind: "wait", label: "Not sending", detail: "Sending plays is off." };
  // stable writes the replay only once its results screen is left
  if (p.phase === "waiting_replay" && p.play.client === "stable") return { kind: "wait", label: "Waiting for replay", detail: "osu! saves it when you leave the results screen." };
  if (p.phase === "waiting_replay") return { kind: "spin", label: "Waiting for replay" };
  if (p.phase === "unbound") return { kind: "off", label: "Not sent", detail: "Wasn't connected when you played" };
  if (p.phase === "held") return { kind: "wait", label: "On hold", detail: p.error?.message };
  if (p.phase === "failed") return { kind: "fail", label: "Not sent", detail: p.error?.message };
  if (p.error?.code === "retrying") return { kind: "wait", label: "Retrying", detail: retryAt };
  if (p.error?.code === "gone") return { kind: "fail", label: "Not submitted", detail: p.error.message };
  switch (r?.state) {
    case undefined:
    case "awaiting_assets": return { kind: "spin", label: "Uploading" };
    case "queued": return { kind: "spin", label: "Submitting" };
    case "validating":
    case "analyzing": return { kind: "spin", label: "Processing" };
    case "deferred": return { kind: "spin", label: "Processing", detail: "Taking a little longer than usual" };
    case "accepted": return { kind: "done", label: "Submitted" };
    case "rejected":
      if (r.error?.code === "duplicate_play") return { kind: "done", label: "Already submitted" };
      return { kind: "fail", label: "Not submitted", detail: r.error?.message };
    case "expired": return { kind: "fail", label: "Not submitted", detail: "The upload took too long" };
    case "deleted": return { kind: "off", label: "Removed" };
    default: return { kind: "spin", label: "Processing" };
  }
}

const SPIN_MS = 900;
const covers = new Map();

// only stamp plays that change while on screen, not everything at startup
const stamped = new Map();
const stampAt = new Map();

function stamp(status, id) {
  const before = stamped.get(id);
  stamped.set(id, status.label);
  if (status.kind === "spin") {
    return el("span", { class: "doing" },
      el("i", { class: "spinner", style: `animation-delay: -${Date.now() % SPIN_MS}ms` }), status.label);
  }
  if (before !== undefined && before !== status.label) stampAt.set(id, Date.now());
  const tilt = -2 - [...id].reduce((sum, ch) => sum + ch.charCodeAt(0), 0) % 6;
  return el("span", {
    class: `stamp ${status.kind}`,
    style: `--tilt: ${tilt}deg; animation-delay: -${Date.now() - (stampAt.get(id) ?? 0)}ms`,
  }, status.label);
}

// icons and colors from the site's ModBadge
const MOD_FILES = {
  HD: "hidden", HR: "hard-rock", DT: "double-time", FL: "flashlight", EZ: "easy", NF: "no-fail",
  HT: "half-time", NC: "nightcore", SD: "sudden-death", PF: "perfect", FI: "fade-in", RD: "random",
  MR: "mirror", SV2: "score-v2", TD: "touch-device", CN: "cinema", CO: "cover", DS: "dual-stages",
  AT: "autoplay", DC: "daycore", NR: "no-release", AC: "accuracy-challenge", IN: "invert", HO: "hold-off",
  CS: "constant-speed", CL: "classic", DA: "difficulty-adjust", WU: "wind-up", WD: "wind-down",
  MU: "muted", AS: "adaptive-speed",
  "1K": "one-key", "2K": "two-keys", "3K": "three-keys", "4K": "four-keys", "5K": "five-keys",
  "6K": "six-keys", "7K": "seven-keys", "8K": "eight-keys", "9K": "nine-keys", "10K": "ten-keys",
};
const MOD_COLORS = {
  red: ["HD", "HR", "DT", "FL", "NC", "SD", "PF", "FI", "CO", "AC"],
  lime: ["EZ", "NF", "HT", "DC", "NR"],
  purple: ["MR", "RD", "DS", "IN", "HO", "CS", "CL", "DA", "1K", "2K", "3K", "4K", "5K", "6K", "7K", "8K", "9K", "10K"],
  blue: ["CN", "AT", "RX", "AP"],
  pink: ["WU", "WD", "MU", "AS"],
  yellow: ["TD", "SV2"],
};
const COLOR = { red: "#ff6666", lime: "#b2ff66", purple: "#8c66ff", blue: "#66ccff", pink: "#ff66ab", yellow: "#ffcc22" };
const modColor = (mod) => COLOR[Object.keys(MOD_COLORS).find((c) => MOD_COLORS[c].includes(mod))] ?? COLOR.red;

// mods come as "HDNC", "4KMR" etc
function modList(name) {
  const mods = name?.match(/10K|[1-9]K|SV2|[A-Z]{2}/g) ?? [];
  return mods.filter((m) => !(m === "DT" && mods.includes("NC")) && !(m === "SD" && mods.includes("PF")));
}

// the speed lazer's speed mods play at unless it's set to a custom one, which goes on the badge like lazer does
const DEFAULT_RATES = { DT: 1.5, NC: 1.5, HT: 0.75, DC: 0.75 };

// an object, not a bare rate, so .map(modBadge) can't pass the index as one
function modBadge(mod, { rate } = {}) {
  const file = MOD_FILES[mod];
  const custom = mod in DEFAULT_RATES && typeof rate === "number" && Math.abs(rate - DEFAULT_RATES[mod]) > 0.001;
  const tail = custom && `${rate.toFixed(2)}×`;
  const badge = el("span", { class: "mod", title: tail ? null : mod, style: `--mod: ${modColor(mod)}` },
    file
      ? el("i", { style: `-webkit-mask-image: url("images/mods/mod-${file}.svg"); mask-image: url("images/mods/mod-${file}.svg")` })
      : el("b", {}, mod));
  if (!tail) return badge;
  return el("span", { class: "mod-rated", title: `${mod} ${tail}`, style: `--mod: ${modColor(mod)}` }, badge, el("span", { class: "tail" }, tail));
}

function cover(p) {
  let node = covers.get(p.id);
  // the cover can turn up later, once the chart is found
  if (!node || (p.cover && !node.dataset.cover)) {
    node = el("div", { class: "cover" });
    if (p.cover) {
      node.dataset.cover = "yes";
      const img = new Image();
      img.onload = () => {
        node.style.setProperty("--cover", `url("${img.src}")`);
        node.classList.add("loaded");
      };
      // ?small: before, this was the whole background, and the window keeps what it loaded for an hour
      img.src = `${BRIDGE}/cover/${encodeURIComponent(p.id)}?small`;
    }
    covers.set(p.id, node);
  }
  return node;
}

// mappers often name the difficulty "[7K] Insane" already
function diffName(keys, version) {
  const k = keys ? `${Math.round(keys)}K` : null;
  if (k && version && new RegExp(`\\b${k}\\b`, "i").test(version)) return version;
  return [k, version].filter(Boolean).join(" ");
}

function chartName(play) {
  const diff = diffName(play.keys, play.version);
  return diff ? `${play.title ?? "Unknown"} [${diff}]` : play.title ?? "Unknown";
}

const playAcc = (play) => (typeof play.accuracy === "number" && play.accuracy > 0 ? `${accText(play.accuracy)}%` : null);

function playRow(p) {
  const status = playStatus(p);
  const diff = diffName(p.play.keys, p.play.version);
  const acc = playAcc(p.play);
  const mods = modList(p.play.mods);
  const holdable = !p.practice && ["waiting_replay", "send"].includes(p.phase);
  const removable = holdable || ["held", "failed", "unbound"].includes(p.phase);
  const sendable = p.sendable && snapshot.sendPlays;
  const play = (what) => () => action(`plays/${encodeURIComponent(p.id)}/${what}`);

  const name = `${p.play.artist ?? ""} - ${chartName(p.play)}`;
  return el("li", { class: `play ${status.kind}` },
    cover(p),
    el("div", { class: "text" },
      p.url
        ? el("a", { class: "title", href: p.url, target: "_blank", rel: "noreferrer", title: `${name}\nOpen on Mania Tracker` }, p.play.title ?? "Unknown")
        : el("span", { class: "title", title: name }, p.play.title ?? "Unknown"),
      p.play.artist && el("span", { class: "artist" }, p.play.artist),
      el("div", { class: "facts" },
        diff && el("span", {}, diff),
        mods.length > 0 && el("span", { class: "mods" }, mods.map((m) => modBadge(m, { rate: p.play.rate }))),
        acc && el("span", {}, acc)),
      (status.detail || removable) && el("span", { class: "detail" }, status.detail && el("span", {}, status.detail),
        holdable && el("button", { class: "link act", disabled: slow, onclick: play(p.onHold ? "send" : "hold") }, p.onHold ? "Send" : "Hold"),
        sendable && el("button", { class: "link act", disabled: slow, onclick: play("send") }, "Send"),
        removable && el("button", { class: "link act", disabled: slow, onclick: play("remove") }, "Remove")),
      rating(p),
    ),
    el("div", { class: "side" },
      stamp(status, p.id),
      el("span", { class: "when" },
        snapshot.analysis && p.analysis && el("button", { class: "look", title: "Analysis", "aria-label": "Analysis", onclick: () => openAnalysis(p) }, icon(CHART)),
        time(p.capturedAt)),
    ),
  );
}

// the site's dan labels are bare: "8+" is the 8+ dan, "gamma-" stays as it is
function danName(d) {
  const name = /^\d/.test(d.label) ? `${d.label} dan` : d.label;
  return d.ln ? `LN ${name}` : name;
}

// the site's badge for a dan, picked as its src/lib/dan-images.ts does. null where it has none
const DAN_GREEK = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "iota", "kappa"];
const DAN_7K = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "gamma", "azimuth", "zenith", "stellium"];
const DAN_6K = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "terra", "celestial", "mystery", "nihility", "finish"];
const DAN_TIERS = { "--": "low", "-": "mid-low", "+": "mid-high", "++": "high" };

function danArt(d, k) {
  const keys = Math.round(Number(k));
  const tier = d.label.match(/[+-]+$/)?.[0] ?? "";
  const bare = d.label.slice(0, d.label.length - tier.length).trim().toLowerCase();
  let file = null;
  if (keys === 7) file = DAN_7K.includes(bare) && `7k/${d.ln ? "ln-" : ""}${bare}.svg`;
  else if (keys === 6) file = DAN_6K.includes(bare) && `6k/${d.ln ? "ln-" : ""}${bare}.svg`;
  else if (keys === 4 && d.ln && /^(1[0-7]|[1-9])$/.test(bare)) file = `ln/${bare}.svg`;
  else if (keys === 4) file = /^([1-9]|10)$/.test(bare) ? `reform/${bare}.svg` : DAN_GREEK.includes(bare) && `reform/${bare}.webp`;
  if (!file) return null;
  if (DAN_TIERS[tier]) file = file.replace(/\.(svg|webp)$/, `-${DAN_TIERS[tier]}.$1?v=4`);
  return `${snapshot.connection.origin}/images/dans/${file}`;
}

// every badge's drawing takes the same area, whatever share of its image it fills: a tall delta and a
// round alpha read as the same size where equal heights wouldn't. a wide one like 10 keeps most of the
// height, or its digits come out smaller than a 3's
const DAN_SIZE = 24;
// 6K and 7K badges are a full disc or hexagon with the level small inside, which reads smaller than a
// 4K badge's bare glyph of the same area
const DAN_LADDER_SCALE = { "6k": 1.5, "7k": 1.5 };

// where a badge goes and how big: its file, its height and the margins that take away its image's
// empty sides, so the drawing alone takes room. a tier's marks widen the image to the right, so that
// side stays
function danLayout(d, keys, scale = 1) {
  const src = danArt(d, keys);
  if (!src || badArt.has(src)) return null;
  const path = src.slice(src.indexOf("/images/dans/") + 13).replace(/\?.*$/, "");
  const file = path.replace(/-(low|mid-low|mid-high|high)\./, ".");
  const [l, t, r, b] = DAN_BOXES[file] ?? [0.2, 0.2, 0.8, 0.8];
  const size = DAN_SIZE * scale * (DAN_LADDER_SCALE[file.split("/")[0]] ?? 1);
  // whole pixels: a badge drawn at a fractional size or offset gets resampled, and comes out blurry
  const h = Math.round(Math.max(size / Math.sqrt((r - l) * (b - t)), (size * 0.9) / (b - t)));
  const px = (x) => `${Math.round(x * h)}px`;
  return { src, h, margin: `${px(-t)} ${path !== file ? "0" : px(r - 1)} ${px(b - 1)} ${px(-l)}` };
}

// the badge, or the name where there's no badge or it doesn't load. off: greyed, with why in note.
// scale: drawn that much smaller, rather than shrunk after, so its art stays sharp
function danBadge(d, keys, off = false, note = null, scale = 1) {
  const name = danName(d);
  const cls = off ? " off" : "";
  const at = danLayout(d, keys, scale);
  if (!at) return el("span", { class: `dan${cls}`, title: note }, name);
  const title = note ? `${name}. ${note}` : name;
  const fine = fineArt(at);
  if (fine) {
    const c = el("canvas", { class: `dan-art${cls}`, role: "img", "aria-label": name, title, width: fine.width, height: fine.height });
    c.style.cssText = `width:${fine.cssWidth}px;height:${at.h}px;margin:${at.margin}`;
    c.getContext("2d").drawImage(fine, 0, 0);
    return c;
  }
  return el("img", { class: `dan-art${cls}`, src: at.src, alt: name, title, style: `height:${at.h}px;margin:${at.margin}`, onerror: () => { badArt.add(at.src); render(); } });
}
const badArt = new Set();

// a rice-and-LN hybrid is one chart, so one badge as the site has it: the side it's filed under at
// full size, the other small at its top right the way an exponent sits, and "Hybrid" under them
function danBadges(dans, keys) {
  if (dans.length < 2) return dans.map((x) => danBadge(x, keys));
  const [main, other] = dans;
  return el("span", { class: "dan-hybrid", title: `Hybrid chart: ${danName(main)}, ${danName(other)}` },
    el("span", { class: "faces" }, danBadge(main, keys), el("span", { class: "other" }, danBadge(other, keys, false, null, 0.6))),
    el("small", {}, "Hybrid"));
}

// the badges' fine hatching turns to a moire pattern when drawn straight at this size, so each is
// drawn at four times its size and halved twice, smoothing it, then kept and copied where it shows
const fineArts = new Map();
// how much larger than its CSS size the page is drawn, the overlay's zoom on top of the screen's.
// in quarter steps, so dragging the overlay's size doesn't redraw every badge at every step
let artZoom = 1;
const artScale = () => Math.ceil((devicePixelRatio || 1) * artZoom * 4) / 4;

function fineArt(at) {
  const scale = artScale();
  const key = `${at.src}@${at.h}@${scale}`;
  const got = fineArts.get(key);
  if (got !== undefined) return got;
  fineArts.set(key, null);
  drawFine(at, scale).then((c) => { fineArts.set(key, c); render(); }, () => {});
  return null;
}

async function drawFine(at, scale) {
  const img = new Image();
  img.src = at.src;
  await img.decode();
  const cssWidth = Math.round((at.h * img.naturalWidth) / img.naturalHeight);
  const [w, h] = [Math.round(cssWidth * scale), Math.round(at.h * scale)];
  let c = document.createElement("canvas");
  [c.width, c.height] = [w * 4, h * 4];
  c.getContext("2d").drawImage(img, 0, 0, c.width, c.height);
  for (const [tw, th] of [[w * 2, h * 2], [w, h]]) {
    const next = document.createElement("canvas");
    [next.width, next.height] = [tw, th];
    const ctx = next.getContext("2d");
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(c, 0, 0, tw, th);
    c = next;
  }
  c.cssWidth = cssWidth;
  return c;
}

// so badges swap in drawn and smoothed, not blank while their files load
function drawnBadges(data) {
  const ats = [data.dan, data.other].filter(Boolean).map((x) => danLayout(x, data.keys)).filter(Boolean);
  return Promise.all(ats.map(async (at) => {
    const scale = artScale();
    const key = `${at.src}@${at.h}@${scale}`;
    if (!fineArts.get(key)) fineArts.set(key, await drawFine(at, scale).catch(() => null));
  }));
}

// Mania Tracker rates 6K to 8K with its own Prism, every other keymode with MinaCalc's MSD. on an
// LN chart the number shown can be its LN rating instead, which Overall doesn't see
function ratingName(keys, ln) {
  const k = Math.round(Number(keys));
  return `${ln ? "LN " : ""}${k >= 6 && k <= 8 ? "Prism" : "MSD"}`;
}

// the patterns under a skillset, as Mania Tracker names them
const SKILL_TAGS = { bracket: "Bracket", chordstream: "Chordstream", delay: "Delay", chordjack: "Chordjack", speedjack: "Speedjack" };

// the skillsets Mania Tracker files a chart under, as its map pages name and color them
const SKILLS = {
  jack: ["Jack", "#ec6a9c"],
  tech: ["Tech", "#83cf6b"],
  speed: ["Speed", "#5ab2f2"],
  stamina: ["Stamina", "#ad6b5d"],
  stream: ["Stream", "#8f6bd8"],
  lngeneral: ["General", "#f07474"],
  lntech: ["Tech", "#83cf6b"],
  lninverse: ["Inverse", "#c59a5c"],
  lnrelease: ["Release", "#46c7b8"],
  lnhybrid: ["All-round", "#f07474"],
  lntechnical: ["Technical", "#83cf6b"],
  lnwalls: ["Walls", "#c59a5c"],
  lnspeed: ["Speed", "#5ab2f2"],
};

const SEVEN_K_LN = ["lngeneral", "lntech", "lninverse", "lnrelease"];

// tech and speed read Tech/Speed, in the first one's color, and a skillset with a pattern under it
// names the strongest: Stream (Bracket)
function skillFact(tiles) {
  const known = (tiles ?? []).filter((t) => SKILLS[t.id]);
  if (!known.length) return null;
  const ln = known.every((t) => t.id.startsWith("ln"));
  // a 7K LN chart filed under all four of its skillsets reads as one name
  if (SEVEN_K_LN.every((id) => known.some((t) => t.id === id))) {
    return el("span", { class: "skill", style: `color: ${SKILLS.lnhybrid[1]}` }, "LN All-round");
  }
  const name = known.map((t) => {
    const tag = SKILL_TAGS[t.tags?.[0]];
    return tag ? `${SKILLS[t.id][0]} (${tag})` : SKILLS[t.id][0];
  }).join("/");
  return el("span", { class: "skill", style: `color: ${SKILLS[known[0].id][1]}` }, ln ? `LN ${name}` : name);
}

// the map selected in osu!, with its MSD and dan worked out here at its rate
let picked = null;
let pickedTimer = 0;
const pickedKey = (m) => m.ett ? `ett:${m.chart}|${m.rate ?? 1}` : `${m.md5}|${m.rate ?? 1}|${m.od ?? ""}|${(m.mods ?? []).join(",")}`;

// the map at song select: osu!'s, or the Etterna chart while Etterna is the game
const shownMap = () => (etternaShown(snapshot.reader) ? etternaMap() : snapshot.reader.map);

async function loadPicked(key) {
  let data = null;
  let moved = false;
  try {
    const res = await fetch(`${BRIDGE}${picked?.url}`);
    if (res.ok) data = await res.json();
    moved = res.status === 409;
  } catch {}
  // osu! has moved on and a new key brings its own load. any other failure shows nothing, not the last map's
  if (picked?.key !== key || moved) return;
  const map = shownMap();
  if (!map) return;
  if (!data) {
    picked.data = { keys: map.keys };
    render();
    return;
  }
  if (pickedKey({ ...map, ...data }) !== key) return;
  data.keys = map.keys;
  await drawnBadges(data);
  if (picked?.key !== key) return;
  picked.data = data;
  render();
}

function pickedMap() {
  const map = shownMap();
  if (!map) {
    picked = null;
    return null;
  }
  const key = pickedKey(map);
  if (picked?.key !== key) {
    const url = map.ett ? `/dan/etterna?chart=${encodeURIComponent(map.chart)}` : `/dan/selected?md5=${map.md5}`;
    picked = { key, url, data: null, last: picked?.data ?? picked?.last ?? null };
    clearTimeout(pickedTimer);
    pickedTimer = setTimeout(() => loadPicked(key), 150);
  }
  // until it's worked out, the last map's MSD and badge stay, faded, and swap when it's ready
  const d = picked.data ?? picked.last;
  const showDans = snapshot.showDans !== false;
  const dans = d && showDans ? [d.dan, d.other].filter(Boolean) : [];
  return el("div", { class: `picked${picked.data ? "" : " stale"}` },
    el("div", { class: "what" },
      map.id
        ? el("a", { class: "title", href: `${snapshot.connection.origin}/maps?map=${map.id}`, target: "_blank", rel: "noreferrer", title: "Open on Mania Tracker" }, map.title ?? "Unknown")
        : el("span", { class: "title" }, map.title ?? "Unknown"),
      el("div", { class: "facts" },
        el("span", {}, diffName(map.keys, map.version)),
        !d
          ? el("span", { class: "msd" }, el("b", { class: "wait" }), ` ${ratingName(map.keys)}`)
          : d.msd != null && el("span", { class: "msd" }, el("b", {}, d.msd.toFixed(2)), ` ${ratingName(map.keys, d.msdLn)}${d.rate === 1 ? "" : ` at ${d.rate}x`}`),
        d && skillFact(d.tiles))),
    showDans && el("div", { class: "dans" }, danBadges(dans, d?.keys)));
}

// maps the site said it has no board for, this session
const boardless = new Set();

function rankButton(p) {
  if (!p.url || !p.md5 || (!p.rank && (p.noBoard || boardless.has(p.md5)))) return null;
  const r = p.rank;
  const open = () => openBoard({ md5: p.md5, artist: p.play.artist, title: p.play.title, version: p.play.version, keys: p.play.keys }, false, !!r, r ?? modVariant(modList(p.play.mods)));
  if (!r) return el("button", { class: "link act board-link", onclick: open }, "Leaderboard");
  return el("button", {
    class: `rank${r.best ? "" : " off"}`,
    title: r.best ? "Your spot on this map's leaderboard" : "Not a new best. Your best is here on this map's leaderboard",
    onclick: open,
  }, `#${r.position}`, r.total && el("span", {}, ` of ${r.total}`));
}

function rating(p) {
  const r = p.rating;
  const rank = rankButton(p);
  const msd = typeof r?.msd === "number";
  const dan = r?.dan && snapshot.showDans !== false;
  if (!rank && !msd && !dan) return null;
  return el("div", { class: "rating" },
    rank,
    msd && el("span", { class: "msd" }, el("b", {}, r.msd.toFixed(2)), ` ${ratingName(p.play.keys)}`),
    dan && danText(r.dan));
}

// the site sends 14 for the middle of the 14th dan and shows it half a level up, so 14.00 to 14.99 is the 14th
const DAN_SHIFT = 0.5;

// on a play the dan reads as its name and the site's number for it, "beta-- (12.05)"
function danText(d) {
  return el("span", { class: `dan-text${d.eligible ? "" : " off"}`, title: d.eligible ? null : "This play doesn't count toward your dan" },
    el("b", {}, danName(d)), typeof d.raw === "number" && ` (${(d.raw + DAN_SHIFT).toFixed(2)})`);
}

// a page of plays sized to the window, so a long session doesn't turn into a long scroll. a row with
// its rating, most rows have one
const ROW_PX = 106;
const PAGER_PX = 40;
let perPage = 5;
let page = 0;

function turnPage(by) {
  page += by;
  render();
}

function playList(plays) {
  const pages = Math.ceil(plays.length / perPage);
  page = Math.max(0, Math.min(page, pages - 1));
  const from = page * perPage;
  const shown = plays.slice(from, from + perPage);
  // kept for every play, not just this page, so flipping back doesn't fade the covers in again
  const ids = new Set(plays.map((p) => p.id));
  for (const cache of [covers, stamped, stampAt]) {
    for (const id of cache.keys()) if (!ids.has(id)) cache.delete(id);
  }
  return el("div", { class: "history" },
    el("ul", { class: "plays" }, shown.map(playRow)),
    pages > 1 && el("div", { class: "pager" },
      el("button", { class: "link", disabled: page === 0, onclick: () => turnPage(-1) }, "Previous"),
      el("span", {}, `${from + 1}–${from + shown.length} of ${plays.length}`),
      el("button", { class: "link", disabled: page === pages - 1, onclick: () => turnPage(1) }, "Next")));
}

function fitPage() {
  const shore = document.querySelector(".shore");
  const list = document.querySelector(".home .plays, .home .standings");
  if (!list || !shore) return;
  const scroller = document.documentElement.classList.contains("framed") ? app : document.scrollingElement;
  const room = innerHeight - (list.getBoundingClientRect().top + scroller.scrollTop) - PAGER_PX - shore.offsetHeight;
  if (list.classList.contains("standings")) {
    const mine = list.querySelector(".mine");
    const fit = Math.max(5, Math.floor((room - (mine ? mine.offsetHeight + parseFloat(getComputedStyle(mine).marginTop) : 0)) / STANDING_PX));
    if (fit === board.perPage) return;
    board.perPage = fit;
    return render();
  }
  const fit = Math.max(3, Math.floor(room / ROW_PX)) * (ROOMY.matches ? 2 : 1);
  if (fit === perPage) return;
  page = Math.floor(page * perPage / fit);
  perPage = fit;
  render();
}
