// the settings' tabs: signs on a rope bridge, the picked one pulling it down where it hangs
const SIGN_DOODLES = {
  account: `<circle cx="12" cy="8.6" r="5.6"/><path d="M2.6 22.5q1.4-6.3 9.4-6.3t9.4 6.3"/>
    <path class="asleep" stroke-width="1.3" d="M8.5 8.2q1 1 2 0M13.5 8.2q1 1 2 0"/>
    <g class="awake"><circle class="dot" cx="9.8" cy="7.9" r="1.1"/><circle class="dot" cx="14.2" cy="7.9" r="1.1"/><path d="M9.9 10.9q2.1 1.6 4.2 0"/></g>`,
  app: `<rect x="2" y="3.5" width="20" height="17" rx="2.6"/><path d="M2 8.6h20"/><circle class="dot" cx="5.2" cy="6.1" r=".95"/><circle class="dot" cx="8.2" cy="6.1" r=".95"/>
    <path class="asleep" d="M9.5 14.5h5"/><path class="awake" d="M5.5 16.6q6.5-6.6 13 0M9 14.2v2.6M12 13.4v3.4M15 14.2v2.6"/>`,
  look: `<path d="M21.3 2.7q-6.6 3-11 9.2l2.6 2.5Q19 9.6 21.3 2.7zM9.8 12.8q-3.4-.2-4.2 3-.5 2.2-2.7 2.9 2.5 2.3 6 1.3 3.3-1 3-4.7"/>
    <path class="awake" d="M14.5 20.8q2.3-1.7 4.3 0t3.7-.6"/>`,
  stream: `<rect x="2" y="7.5" width="20" height="14" rx="3"/><path d="M7.5 2.5l4.5 5 4.5-5"/>
    <path class="asleep" d="M9.5 14.5h5"/><path class="awake dot" d="M10 11.2v6.6l5.4-3.3z"/>`,
};
const SWING_MS = 620;
const SIGN_SAG = 12;
const SIGN_HEIGHT = 52;

// kept across redraws, or one would cut a swing short
let signs = null;

// a board's outline, its wobble drawn in: through the ink filter it would be filtered again at every step of a swing
function boardLine(w, h, seed) {
  const o = (k) => TIDE[(k * 3 + seed * 7) % TIDE.length] * 0.7;
  return `M8 ${o(0)}Q${w * 0.3} ${o(1)} ${w * 0.5} ${o(2)}T${w - 8} ${o(3)}Q${w} ${o(3)} ${w + o(4)} 8`
    + `Q${w + o(5)} ${h / 2} ${w + o(6)} ${h - 8}Q${w} ${h} ${w - 8} ${h + o(7)}Q${w * 0.7} ${h + o(8)} ${w * 0.45} ${h + o(9)}T8 ${h + o(10)}`
    + `Q0 ${h} ${o(11)} ${h - 8}Q${o(12)} ${h / 2} ${o(13)} 8Q0 0 8 ${o(0)}z`;
}

function ropeBridge(tabs, pick) {
  const node = el("div", { class: "signs", role: "tablist", "aria-label": "Settings" });
  node.innerHTML = `<svg class="ropes" aria-hidden="true"><path class="tie"/><path class="plank"/><path class="rope"/><path class="rope"/>
    <path class="pole" d="M-9 .5q4-1 8.5 0q.6 18 0 36q-4 1-8.5 0q-.7-18 0-36z"/><svg x="100%" overflow="visible"><path class="pole" d="M.5 .5q4-1 8.5 0q.7 18 0 36q-4 1-8.5 0q-.6-18 0-36z"/></svg></svg>`;
  const [ties, planks, deck, rail] = node.querySelectorAll(".ropes > path");
  const boards = tabs.map(([key, text], i) => {
    const b = el("button", { class: "hang", role: "tab", onclick: () => pick(key), onkeydown: (ev) => {
      const step = { ArrowRight: 1, ArrowLeft: -1 }[ev.key];
      if (!step) return;
      ev.preventDefault();
      const to = (i + step + tabs.length) % tabs.length;
      boards[to].focus();
      pick(tabs[to][0]);
    } });
    b.innerHTML = `<svg class="hang-wood" aria-hidden="true"><path/></svg><svg class="doodle" viewBox="0 0 24 24" aria-hidden="true">${SIGN_DOODLES[key]}</svg>`;
    b.append(el("span", {}, text));
    node.append(b);
    return b;
  });

  let width = 0;
  let boardWidth = 0;
  let at = null;
  let pull = tabs.map(() => 0);
  let frame = 0;
  const mid = (i) => (width * (i + 0.5)) / tabs.length;
  const sag = (x) => pull.reduce((y, p, i) => y + SIGN_SAG * p * Math.exp(-(((x - mid(i)) / (width * 0.12)) ** 2)), 22 + 7 * Math.sin((Math.PI * x) / width));
  const line = (lift) => Array.from({ length: 49 }, (_, k) => `${k ? "L" : "M"}${((width * k) / 48).toFixed(1)} ${(sag((width * k) / 48) - lift).toFixed(1)}`).join("");
  const draw = () => {
    if (!width) return;
    const n = Math.round(width / 13);
    let wood = "";
    let strings = "";
    for (let k = 1; k < n; k++) {
      const x = (width * k) / n;
      const y = sag(x);
      wood += `M${(x - 3.5).toFixed(1)} ${(y + 3).toFixed(1)}h7`;
      if (k % 3 === 0) strings += `M${x.toFixed(1)} ${y.toFixed(1)}v-15`;
    }
    const half = boardWidth / 2 - 9;
    boards.forEach((b, i) => {
      const top = sag(mid(i)) + 11;
      b.style.transform = `translateY(${top.toFixed(2)}px)`;
      for (const x of [mid(i) - half, mid(i) + half]) strings += `M${x.toFixed(1)} ${(sag(x) + 4).toFixed(1)}V${(top + 1).toFixed(1)}`;
    });
    ties.setAttribute("d", strings);
    planks.setAttribute("d", wood);
    deck.setAttribute("d", line(0));
    rail.setAttribute("d", line(15));
  };
  new ResizeObserver(() => {
    // 0 while it's off the page
    if (!node.clientWidth || node.clientWidth === width) return;
    width = node.clientWidth;
    boardWidth = boards[0].clientWidth;
    boards.forEach((b, i) => b.querySelector(".hang-wood path").setAttribute("d", boardLine(boardWidth, SIGN_HEIGHT, i)));
    draw();
  }).observe(node);

  const show = (key, still) => {
    const to = tabs.map(([k]) => Number(k === key));
    if (key === at && !still) return;
    at = key;
    boards.forEach((b, i) => {
      b.classList.toggle("on", !!to[i]);
      b.setAttribute("aria-selected", String(!!to[i]));
      b.tabIndex = to[i] ? 0 : -1;
    });
    cancelAnimationFrame(frame);
    if (still || STILL.matches) {
      pull = to;
      return draw();
    }
    const from = pull;
    const start = performance.now();
    const step = (now) => {
      const t = Math.min(1, Math.max(0, now - start) / SWING_MS);
      const e = t === 1 ? 1 : 1 - Math.exp(-6 * t) * Math.cos(9 * t);
      pull = from.map((p, i) => p + (to[i] - p) * e);
      draw();
      if (t < 1) frame = requestAnimationFrame(step);
    };
    frame = requestAnimationFrame(step);
  };
  return { node, show, keys: tabs.map(([k]) => k).join() };
}

function settingsSigns(tabs, key, pick) {
  const fresh = signs?.keys !== tabs.map(([k]) => k).join();
  if (fresh) signs = ropeBridge(tabs, pick);
  signs.show(key, fresh);
  return signs.node;
}
