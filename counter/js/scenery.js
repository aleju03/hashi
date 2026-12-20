// loops are offset from the clock so a re-render doesn't restart them
function loop(ms, at = 0) {
  return `animation-duration: ${ms}ms; animation-delay: -${(Date.now() + at * ms) % ms}ms`;
}

const LEAF_MS = 700;
const BOB_MS = 2400;
let leafPose = "up";
let leafAt = 0;

function leaf(pose) {
  if (pose !== leafPose) {
    leafPose = pose;
    leafAt = Date.now();
  }
  const moved = Math.min(Date.now() - leafAt, LEAF_MS);
  const bob = moved < LEAF_MS ? LEAF_MS - moved : -((Date.now() - leafAt - LEAF_MS) % BOB_MS);
  return `class="leaf ${pose}" style="animation-delay: -${moved}ms, ${bob}ms"`;
}

const STILL = matchMedia("(prefers-reduced-motion: reduce)");
const CROSS_MS = 1350;
let crossNoteMs = 1200;
let reach = 300;
let wasConnecting = false;
let crossAt = 0;
let crossTimer = null;

function cross() {
  crossAt = Date.now();
  clearTimeout(crossTimer);
  crossTimer = setTimeout(iris, CROSS_MS);
}

// plain fills under a clip-path, an ink filter over the whole window is too slow to animate
async function iris() {
  const sign = document.querySelector(".sign.landing circle")?.getBoundingClientRect();
  if (!crossAt || !sign) return;
  const from = { x: sign.x + sign.width / 2, y: sign.y + sign.height / 2, r: sign.width / 2 };
  const cover = el("div", { class: "iris" }, el("i"), el("i"));
  document.body.append(cover);
  const move = (a, b, timing) => Promise.all([...cover.children].map((layer, i) => {
    const clip = ({ x, y, r }) => `circle(${Math.max(0, r + (i ? -1.5 : 1.5))}px at ${x}px ${y}px)`;
    return layer.animate({ clipPath: [clip(a), clip(b)] }, { ...timing, fill: "forwards" }).finished;
  }));
  const full = { ...from, r: Math.hypot(Math.max(from.x, innerWidth - from.x), Math.max(from.y, innerHeight - from.y)) + 8 };
  await move(from, full, { duration: 380, easing: "cubic-bezier(0.5, 0, 0.9, 0.4)" });
  crossAt = 0;
  render();
  const face = document.querySelector(".me .face")?.getBoundingClientRect();
  const to = face ? { x: face.x + face.width / 2, y: face.y + face.height / 2, r: face.width / 2 } : { ...from, r: 0 };
  await move(full, to, { duration: 420, easing: "cubic-bezier(0.3, 0.6, 0.2, 1)" });
  await cover.animate({ opacity: [1, 0] }, { duration: 160, fill: "forwards" }).finished;
  cover.remove();
}

const NOTE_MS = 3600;

function bridge(rows, pose) {
  const crossed = Date.now() - crossAt;
  const landing = pose === "flat" && crossAt;
  const notes = pose !== "flat" && rows.osu.state === "ok" ? [0, 1, 2].map((i) => loop(NOTE_MS, i / 3)) : [];
  const overs = pose === "flat"
    ? [0, 1, 2].map((i) => `animation-duration: ${crossNoteMs}ms; animation-delay: ${150 + i * crossNoteMs / 3 - crossed}ms`)
    : [];
  // first note reaches the sign 72% into its loop
  const lit = 150 + crossNoteMs * 0.72;
  const water = `M${-reach} 246q10-3 20 0${"t20 0".repeat(reach / 10 + 19)}V300H${-reach}z`;
  // filled outside the wobble: webkitgtk's filters shift dark colors a little, and the river under it isn't filtered
  const drift = loop(4000);
  const node = el("div", { class: "scene" }, Object.entries(rows).map(([at, r]) =>
    el("div", { class: `tag at-${at} is-${r.state}` },
      el("b", {}, r.name),
      r.detail && el("span", { class: "detail" }, r.detail),
      r.sub && el("span", { class: "sub" }, r.sub))));
  node.insertAdjacentHTML("afterbegin", `<svg viewBox="0 44 400 224" aria-hidden="true"><g class="ink">
    <path class="land" d="M${-reach} 200H54q10 1 12 14l8 60H${-reach}z"/>
    <path class="land" d="M${400 + reach} 200H346q-10 1-12 14l-8 60H${400 + reach}z"/>
    <path class="line" d="M69 233q40-31 83-7M331 233q-40-31-83-7"/>
    <rect class="solid" x="152" y="205" width="16" height="70"/>
    <rect class="solid" x="232" y="205" width="16" height="70"/>
    <g ${leaf(pose)}><rect class="solid" x="166" y="199" width="72" height="8" rx="2"/><path class="line" d="M184 199v8M202 199v8M220 199v8"/></g>
    <rect class="solid" x="46" y="200" width="122" height="7" rx="2"/>
    <rect class="solid" x="232" y="200" width="122" height="7" rx="2"/>
    <path class="solid" d="M229 200v-25l11-10 11 10v25z"/>
    <path class="line" d="M240 181v8"/>
    <g class="light is-${rows.osu.state}">
      <path class="line" d="M130 200v-31"/>
      <rect class="solid" x="121" y="134" width="18" height="36" rx="8"/>
      <circle class="lamp stop" cx="130" cy="145" r="4.5" style="${loop(1000)}"/>
      <circle class="lamp go" cx="130" cy="159" r="4.5"/>
    </g>
    ${notes.map((style) => `<g class="note" style="${style}"><rect x="-11" y="-7" width="22" height="7" rx="1.5"/></g>`).join("")}
    ${overs.map((style) => `<g class="note over" style="${style}"><rect x="-11" y="-7" width="22" height="7" rx="1.5"/></g>`).join("")}
    <g class="sign is-${rows.osu.state}">
      <path class="line" d="M30 186v14"/>
      <circle cx="30" cy="164" r="22"/>
      <text x="30" y="168.5" text-anchor="middle">osu!</text>
    </g>
    <g class="sign is-${rows.site.state}${landing ? " landing" : ""}" style="--lit: ${lit}ms; --waited: -${crossed}ms">
      <path class="line" d="M370 186v14"/>
      <circle cx="370" cy="164" r="22"/>
      <path class="glyph" d="M356 159h12v-8l14 13-14 13v-8h-12z" style="${pose === "flat" ? "" : loop(1000)}"/>
    </g>
    ${landing ? `<path class="line spark" d="M-14-4l-7-8M0-9v-11M14-4l7-8" style="animation-delay: ${lit - crossed}ms"/>` : ""}
  </g>
    <path class="water" d="${water}" style="${drift}"/>
    <g class="ink">
    <path class="water edge" d="${water}" style="${drift}"/>
    <path class="ripple" d="M88 259q5-3 10 0t10 0M286 262q5-3 10 0t10 0M12 263q5-3 10 0"/>
    ${notes.map((style) => `<path class="line splash" d="M-8-2l-5-7M0-4v-9M8-2l5-7" style="${style}"/>`).join("")}
  </g></svg>`);
  return node;
}

function riverbed() {
  const node = el("div", { class: "bed" });
  node.innerHTML = `<svg viewBox="0 0 400 76" aria-hidden="true"><g class="ink">
    <g class="fish" style="--from: ${-reach + 250}px; --to: ${reach + 150}px; ${loop(44 * (reach * 2 - 100))}"><path d="M-10 0q9-9 19 0q-10 9-19 0zM-10 0l-7-5v10z"/><circle cx="4" cy="-1" r="1"/></g>
    <path class="line" d="M${-reach} 66q25-5 50 0${"t50 0".repeat(reach / 25 + 7)}"/>
    <path class="line" d="M322 65q-5-8 0-15t0-14M333 65q4-7 0-12t1-11M58 66q-4-6 0-11t-1-9"/>
    <rect class="sunk" x="148" y="57" width="22" height="7" rx="1.5" transform="rotate(-5 159 61)"/>
    <rect class="sunk" x="196" y="58" width="22" height="7" rx="1.5" transform="rotate(3 207 62)"/>
    <rect class="sunk" x="241" y="56" width="22" height="7" rx="1.5" transform="rotate(-12 252 60)"/>
  </g></svg>`;
  return node;
}

const SUPPORT = "https://mania-tracker.com/support";
const BOB_SUPPORT_MS = 3200;

const NEXT_LOOK_MS = 6000;

// the player in the boat, in one supporter look after another until they pick through them themselves
const moored = { looks: null, at: 0, picked: false, img: null };

async function loadBoatLooks() {
  if (moored.looks) return;
  moored.looks = [];
  const looks = await fetch(`${BRIDGE}/looks/samples`).then((r) => (r.ok ? r.json() : [])).catch(() => []);
  if (!looks.length) return;
  moored.looks = looks;
  moored.at = Math.floor(Math.random() * looks.length);
  fetchBoatLook(0);
  fetchBoatLook(1);
  render();
}

// its art is there by the time it's shown
function fetchBoatLook(ahead) {
  const { frame } = moored.looks[(moored.at + ahead) % moored.looks.length];
  new Image().src = frame.round ?? frame.still;
}

function nextBoatLook() {
  const dock = document.querySelector(".support-dock");
  if (!dock || moored.looks.length < 2) return;
  moored.at = (moored.at + 1) % moored.looks.length;
  fetchBoatLook(1);
  const focused = dock.contains(document.activeElement);
  const next = support(true);
  dock.replaceWith(next);
  if (focused) next.querySelector(".support").focus();
}

setInterval(() => {
  const dock = document.querySelector(".support-dock");
  if (!dock || moored.picked || STILL.matches || document.hidden || dock.matches(":hover, :focus-within")) return;
  const { top, bottom } = dock.getBoundingClientRect();
  if (top < innerHeight && bottom > 0) nextBoatLook();
}, NEXT_LOOK_MS);

// moored on the shore under the settings
function support(hop = false) {
  loadBoatLooks();
  const c = snapshot.connection;
  const look = moored.looks[moored.at];
  if (c.avatarUrl && moored.img?.getAttribute("src") !== c.avatarUrl) moored.img = el("img", { src: c.avatarUrl, alt: "", draggable: "false" });
  const aboard = !!c.avatarUrl;
  const layer = (cls, art) => {
    const node = el("span", { class: cls });
    node.innerHTML = `<svg viewBox="0 0 92 60" width="110" height="72" aria-hidden="true"><g class="ink">${art}</g></svg>`;
    return node;
  };
  const boat = [
    layer("back", `<path class="mast" d="M64 39V9"/><path class="flag" d="M64 9l15 4.5l-15 4.5z"/>${aboard ? "" : '<path class="heart" d="M35 39q-13-8.500-13-16.500q0-6.500 6.500-6.500q4.300 0 6.500 4.300q2.200-4.300 6.500-4.300q6.500 0 6.500 6.500q0 8-13 16.500z"/>'}`),
    aboard && lookFace(`support-face${hop ? " hop" : ""}`, moored.img, look?.frame, 46, { key: "boat" }),
    layer("front", '<path class="hull" d="M3 37q36 5 72 0l-8 13q-28 4-56 0z"/><path class="plank" d="M11 44q28 3 56 0"/>'),
  ];
  const style = loop(BOB_SUPPORT_MS);
  const ripples = layer("water-line", `<g class="ripples" style="${style}"><path d="M-6 47q4-3 8 0t8 0"/><path d="M76 47q4-3 8 0t8 0"/></g>`);
  return el("div", { class: "support-dock" },
    aboard && el("span", { class: `support-name${hop ? " hop" : ""}` }, styledName(playerName(c), look?.name)),
    look && aboard
      ? el("button", {
          class: "support", title: "Try another look", "aria-label": "Try another look",
          onclick: () => {
            moored.picked = true;
            nextBoatLook();
          },
        }, ripples, el("span", { class: "boat", style }, boat))
      : el("span", { class: "support" }, ripples, el("span", { class: "boat", style }, boat)),
    el("a", { class: "support-say", href: SUPPORT, target: "_blank", rel: "noreferrer" }, "Become a supporter"));
}

// the water's line, its wobble drawn in: through the ink filter, each move of it or the fish had the
// whole strip filtered again, a full core of it
const TIDE = [0.9, -1.2, 0.3, 1.4, -0.6, -1.3, 0.7, 0.2, -1, 1.2, -0.3, 0.8, -1.4, 0.5, 1.1, -0.8, 0.1, 1.3, -1.1, -0.2];
const TIDE_WIDTH = TIDE.length * 20;
const TIDE_LINE = TIDE.map((y, i) => {
  const rise = TIDE[(i + 1) % TIDE.length] - y;
  return `q10 ${((i % 2 ? 3 : -3) + rise / 2).toFixed(2)} 20 ${rise.toFixed(2)}`;
}).join("");

// the lines between rows, cut out with their wobble for the same reason. 1-3 so neighbours differ
for (const n of [1, 2, 3]) {
  const steps = Math.ceil((Math.max(screen.width, 1920) * 1.25) / 20);
  const edge = (y) => Array.from({ length: steps + 1 }, (_, i) => `${i * 20} ${(y + TIDE[(i * 3 + n * 7) % TIDE.length] * 0.5).toFixed(2)}`);
  document.documentElement.style.setProperty(`--cut${n}`, `path("M${edge(4).join("L")}L${edge(6).reverse().join("L")}z")`);
}

function shore(boat = false, away = null) {
  const node = el("div", { class: boat ? "shore moored" : "shore" });
  const width = Math.max(innerWidth, 400);
  // as wide as the window could ever get
  const water = Math.max(screen.width, width);
  node.innerHTML = `<svg width="100%" height="72" aria-hidden="true">
    <svg y="100%" overflow="visible">
      <path class="water" d="M-40 ${-66 + TIDE[0]}${TIDE_LINE.repeat(Math.ceil((water + 40) / TIDE_WIDTH) + 1)}V10H-40z" style="${loop(90000)}"/>
      <g transform="translate(0 -56)"><g class="fish" style="--from: -40px; --to: ${width + 40}px; ${loop(88 * (width + 80))}"><path d="M-10 0q9-9 19 0q-10 9-19 0zM-10 0l-7-5v10z"/><circle cx="4" cy="-1" r="1"/></g></g>
    </svg>
    <svg y="100%" overflow="visible">
      <path class="line still" d="M28 0q-5-10 0-19t0-17t1-12M40 0q4-9 0-15t1-13M52 0q-3-6 0-11"/>
      <svg x="64%" overflow="visible"><g class="still">
        <rect class="sunk" x="-34" y="-11" width="22" height="7" rx="1.5" transform="rotate(-5 -23 -7)"/>
        <rect class="sunk" x="6" y="-10" width="22" height="7" rx="1.5" transform="rotate(4 17 -6)"/>
      </g></svg>
      <svg x="100%" overflow="visible">
        <path class="line still" d="M-32 0q-4-9 0-16t0-14t1-10M-44 0q4-7 0-12t1-10"/>
        <rect class="sunk still" x="-98" y="-12" width="22" height="7" rx="1.5" transform="rotate(-10 -87 -8)"/>
      </svg>
    </svg>
  </svg>`;
  if (boat) node.append(support());
  if (away) node.append(away);
  return node;
}

function rows(site) {
  const { reader } = snapshot;
  const osuOpen = reader.connected && reader.osu;
  return {
    osu: osuOpen
      ? { state: "ok", name: gameName(reader), detail: osuLabel(reader), sub: reader.player }
      : reader.blocked
        ? { state: "warn", name: "osu!", detail: "Can't be read" }
        : { state: "idle", name: "osu!", detail: "Not open" },
    site,
  };
}

function intro(pose) {
  return bridge(rows({
    up: { state: "idle", name: "Mania Tracker", detail: "Not connected" },
    down: { state: "spin", name: "Mania Tracker", detail: "Waiting for you" },
    flat: { state: "ok", name: "Mania Tracker", detail: "Connected" },
  }[pose]), pose);
}

function waiting() {
  const node = el("div", { class: "blank" });
  node.innerHTML = `<svg width="100%" height="52" aria-hidden="true"><g class="still">
    <rect class="dashed" x="1" y="1" width="72" height="50" rx="8"/>
    <path class="thick" d="M88 12h96"/>
    <path d="M88 26h58M88 41h26M124 41h18M152 41h30"/>
    <svg x="100%" overflow="visible">
      <rect class="dashed" x="-84" y="13" width="78" height="24" rx="6" transform="rotate(-5 -45 25)"/>
    </svg>
  </g></svg>`;
  return node;
}

// animated ink wobble. ink1-3 are static variants so neighbouring rows differ
const INK = 2.6;
const INK_MS = 700;

function inkFilter() {
  document.body.insertAdjacentHTML("beforeend", `<svg class="defs" width="0" height="0" aria-hidden="true">
    <filter id="ink" x="-5%" y="-5%" width="110%" height="110%" color-interpolation-filters="sRGB">
      <feTurbulence type="fractalNoise" baseFrequency="0.04" numOctaves="2" seed="1" result="from"/>
      <feTurbulence type="fractalNoise" baseFrequency="0.04" numOctaves="2" seed="2" result="to"/>
      <feComposite in="from" in2="to" operator="arithmetic" k1="0" k2="1" k3="0" k4="0" result="noise"/>
      <feDisplacementMap in="SourceGraphic" in2="noise" scale="${INK}" xChannelSelector="R" yChannelSelector="G"/>
    </filter>${[1, 2, 3].map((n) => `
    <filter id="ink${n}" x="-5%" y="-5%" width="110%" height="110%" color-interpolation-filters="sRGB">
      <feTurbulence type="fractalNoise" baseFrequency="0.04" numOctaves="2" seed="${n * 13}" result="noise"/>
      <feDisplacementMap in="SourceGraphic" in2="noise" scale="${INK}" xChannelSelector="R" yChannelSelector="G"/>
    </filter>`).join("")}</svg>`);
  const [from, to] = document.querySelectorAll("#ink feTurbulence");
  const mix = document.querySelector("#ink feComposite");
  const push = document.querySelector("#ink feDisplacementMap");
  let seed = 2;
  let start = 0;
  let last = 0;
  let running = false;
  const frame = (now) => {
    // 30fps
    if (now - last >= 30) {
      if (STILL.matches || !document.querySelector(".scene, .opening")) {
        running = false;
        return;
      }
      last = now;
      let t = (now - start) / INK_MS;
      if (t >= 1) {
        from.setAttribute("seed", seed);
        to.setAttribute("seed", (seed = seed % 999 + 1));
        start = now;
        t = 0;
      }
      mix.setAttribute("k2", 1 - t);
      mix.setAttribute("k3", t);
      // averaging two patterns flattens it, compensate
      push.setAttribute("scale", INK / Math.hypot(1 - t, t));
    }
    requestAnimationFrame(frame);
  };
  wakeInk = () => {
    if (running) return;
    running = true;
    requestAnimationFrame(frame);
  };
  STILL.addEventListener("change", wakeInk);
}

// the loop stops while nothing on screen is inked
let wakeInk = () => {};

// overlay scrollbar, the page still scrolls natively
function scrollbar() {
  const bar = el("div", { class: "scrollbar", hidden: "" }, el("i"));
  const thumb = bar.firstChild;
  document.body.append(bar);
  const page = () => document.documentElement.classList.contains("framed") ? app : document.scrollingElement;
  const MIN = 40;
  const update = () => {
    const p = page();
    document.documentElement.classList.toggle("scrolled", p.scrollTop > 0);
    const over = p.scrollHeight - p.clientHeight;
    bar.hidden = over <= 1;
    if (bar.hidden) return;
    const track = bar.clientHeight;
    const size = Math.max(MIN, track * p.clientHeight / p.scrollHeight);
    thumb.style.height = `${size}px`;
    thumb.style.top = `${(track - size) * p.scrollTop / over}px`;
  };
  bar.addEventListener("pointerdown", (e) => {
    e.preventDefault();
    const p = page();
    const track = bar.clientHeight;
    const size = thumb.offsetHeight;
    const per = (p.scrollHeight - p.clientHeight) / Math.max(1, track - size);
    if (e.target !== thumb) p.scrollTop = (e.clientY - bar.getBoundingClientRect().top - size / 2) * per;
    const from = e.clientY;
    const start = p.scrollTop;
    bar.setPointerCapture(e.pointerId);
    bar.classList.add("dragging");
    const move = (m) => { p.scrollTop = start + (m.clientY - from) * per; };
    const up = () => {
      bar.classList.remove("dragging");
      bar.removeEventListener("pointermove", move);
    };
    bar.addEventListener("pointermove", move);
    bar.addEventListener("pointerup", up, { once: true });
    bar.addEventListener("pointercancel", up, { once: true });
  });
  let queued = false;
  const soon = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => { queued = false; update(); });
  };
  document.addEventListener("scroll", soon, true);
  addEventListener("resize", soon);
  new MutationObserver(soon).observe(app, { childList: true, subtree: true });
  new ResizeObserver(soon).observe(app);
}

const OPENING_MS = 1300;

async function openingScreen() {
  document.documentElement.classList.add("alone");
  if (!STILL.matches) {
    const node = el("div", { class: "opening" });
    node.innerHTML = `<svg viewBox="0 0 160 160" width="160" height="160" aria-hidden="true"><g class="ink">
      <clipPath id="opening-disc"><circle cx="80" cy="80" r="70"/></clipPath>
      <circle class="disc" cx="80" cy="80" r="70"/>
      <g clip-path="url(#opening-disc)">
        <path class="arrow" d="M50 39h29V23l32 31-32 31V69H50z"/>
        <path class="line spark" d="M-14-4l-7-8M0-9v-11M14-4l7-8"/>
        <path class="deck" d="M-10 103H19Q80 74 141 103H170V147H111A31 33 0 0 0 49 147H-10z"/>
        <path class="water" d="M-60 131q10-3 20 0${"t20 0".repeat(13)}V170H-60z" style="${loop(4000)}"/>
      </g>
      <circle class="rim" cx="80" cy="80" r="70"/>
    </g></svg>`;
    document.body.append(node);
    wakeInk();
    await new Promise((resolve) => setTimeout(resolve, OPENING_MS));
    await node.animate({ opacity: [1, 0] }, { duration: 240, easing: "steps(4)", fill: "forwards" }).finished;
  }
  windowAction("opened");
}
