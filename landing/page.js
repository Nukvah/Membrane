{
  // Downloads: the visitor's system first. The page is written for Windows.
  if (/Linux/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent)) {
    const get = document.getElementById("get"), other = document.getElementById("other");
    [get.href, other.href] = [other.href, get.href];
    get.textContent = "Download for Debian";
    other.textContent = "Windows installer";
  }

  // The réseau: crosses on a regular grid over the photograph, a larger one in the middle,
  // left out where they would strike through text.
  const hero = document.querySelector(".hero"), reseau = document.querySelector(".reseau");
  const drawCrosses = () => {
    const box = hero.getBoundingClientRect(), w = box.width, h = box.height, step = w / (w > 700 ? 8 : 4);
    const text = [...hero.querySelectorAll("nav a, h1, .pitch p, .actions a")].map((e) => {
      const r = document.createRange(); r.selectNodeContents(e);
      const t = e.matches(".button") ? e.getBoundingClientRect() : r.getBoundingClientRect();
      return [t.left - box.left - 16, t.top - box.top - 12, t.right - box.left + 16, t.bottom - box.top + 12];
    });
    let d = "";
    for (let i = -4; i <= 4; i++)
      for (let j = -Math.ceil(h / step); j <= h / step; j++) {
        const x = Math.round(w / 2 + i * step) + .5, y = Math.round(h / 2 + j * step) + .5, a = i || j ? 8 : 18;
        if (y < 0 || y > h || text.some(([l, t, r, b]) => x > l && x < r && y > t - a + 8 && y < b + a - 8)) continue;
        d += `M${x - a} ${y}h${2 * a}M${x} ${y - a}v${2 * a}`;
      }
    reseau.innerHTML = `<path d="${d}"/>`;
  };
  new ResizeObserver(drawCrosses).observe(hero);
  document.fonts?.ready.then(drawCrosses);

  // Medians in seconds, seeds 1-5, 15 December 2026 (wiki: Engine race).
  const clients = ["Membrane", "libtorrent", "qBittorrent", "librqbit", "Transmission", "rTorrent", "aria2", "anacrolix"];
  const no = "didn’t connect in this test";
  const swarms = [
    { name: "Peers that trade", best: 21.4, tick: 20, max: 130, t: [21.6, 24.5, 51.2, 27.1, 68.3, 126.7, 55.1, 70.4],
      what: "Twenty peers want pieces too, and keep sending only while you send to them. Two slow seeds." },
    { name: "Rare pieces", best: 42.7, tick: 20, max: 120, t: [42.8, 44.6, 43.9, 60.2, 111.7, 104.9, 46.6, 43.0],
      what: "Forty pieces are held by only two slow peers, and both leave after 45 seconds." },
    { name: "Mixed peers", best: 42.7, tick: 10, max: 60, t: [42.8, 43.3, 43.3, 59.0, 53.0, 47.9, 46.2, 43.0],
      what: "Three seeds and thirty peers with part of the torrent, from very slow to fast. Some leave, some join." },
    { name: "Slow last pieces", best: 12.0, tick: 5, max: 30, t: [12.0, 12.2, 12.3, 17.0, 28.5, 12.5, 18.3, 13.7],
      what: "Two fast seeds and thirty very slow ones. A piece left with a slow seed holds up the finish." },
    { name: "From a magnet link", best: 0, tick: 10, max: 50, t: [38.5, 38.7, 39.6, 42.7, no, 39.1, 43.0, 38.7],
      what: "Only a magnet link to start from. The clock starts when the client does." },
    { name: "Peers that find you", best: 0, tick: 10, max: 55, t: [38.5, 38.8, 44.2, no, 50.0, 49.4, 41.2, 38.7],
      what: "The same magnet link, but the peers connect to the client instead of the other way round." },
    { name: "Rough connections", best: 44.8, tick: 10, max: 65, t: [45.6, 48.8, 46.9, 56.3, 59.4, 46.7, 48.4, 48.2],
      what: "Peers stall, leave and come back, and one fast peer sends bad data." },
    { name: "Forty torrents at once", best: 16.1, tick: 5, max: 35, t: [16.3, 33.4, 17.9, 16.3, 26.5, 21.8, "finished 7 of 40", 16.6],
      what: "Forty small torrents, all started together." },
    { name: "Sharing a new torrent", best: 32.0, tick: 10, max: 70, t: [34.4, 60.9, 38.9, no, 56.3, 64.7, 40.2, 64.7],
      what: "The client is the only seed. Time until the other peers together hold the first full copy." },
  ];
  const picker = document.querySelector(".picker"), plot = document.querySelector(".plot");
  const rowOf = new Map();
  plot.innerHTML = clients.map((c, i) => `<div class="row${i ? "" : " us"}"><b>${c}</b><div class="track"><div class="bar"></div><i></i><small></small></div></div>`).join("")
    + `<div class="axis" aria-hidden="true"></div>`;
  clients.forEach((c, i) => rowOf.set(i, plot.children[i]));
  const axis = plot.lastElementChild;

  const show = (n) => {
    const s = swarms[n];
    [...picker.children].forEach((b, i) => { b.setAttribute("aria-checked", i === n); b.tabIndex = i === n ? 0 : -1; });
    document.querySelector(".what").textContent = s.what;
    document.querySelector(".scale").textContent = s.best
      ? `The best time possible in this swarm is ${s.best.toFixed(1)} s.`
      : "The best time possible differs from run to run in this swarm.";
    const order = clients.map((_, i) => i).sort((a, b) => (+s.t[a] || 999) - (+s.t[b] || 999) || a - b);
    order.forEach((i) => {
      const row = rowOf.get(i), v = s.t[i], timed = typeof v === "number";
      row.querySelector(".bar").style.width = timed ? `${v / s.max * 100}%` : "0";
      row.querySelector("i").textContent = timed ? `${v.toFixed(1)} s` : v;
      const late = timed ? v - s.t[0] : 0;
      row.querySelector("small").textContent = !timed || !i ? "" : late < .05 ? "level" : `+${late.toFixed(1)} s`;
      plot.insertBefore(row, axis);
    });
    let marks = "";
    for (let t = 0; t <= s.max; t += s.tick)
      marks += `<span style="left:${t / s.max * 100}%"><svg viewBox="0 0 15 15"><path d="M0 7.5H15M7.5 0V15"/></svg>${t}${t ? "" : " s"}</span>`;
    axis.innerHTML = marks;
  };
  picker.innerHTML = swarms.map((s) => `<button type="button" role="radio">${s.name}</button>`).join("");
  [...picker.children].forEach((b, i) => {
    b.addEventListener("click", () => show(i));
    b.addEventListener("keydown", (e) => {
      const d = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
      if (!d) return;
      e.preventDefault();
      const n = (i + d + swarms.length) % swarms.length;
      show(n); picker.children[n].focus();
    });
  });
  show(0);

  // Peak memory (PSS) in MiB with forty torrents, same day.
  const memory = [["anacrolix", 686.4], ["rTorrent", 652.4], ["qBittorrent", 645.8], ["libtorrent", 467.7],
    ["Transmission", 69.6], ["librqbit", 36.9], ["aria2", 19.0], ["Membrane", 14.4]];
  document.querySelector(".frames").innerHTML = memory.map(([n, m]) =>
    `<div${n === "Membrane" ? ' class="us"' : ""}><span style="--s:${Math.sqrt(m).toFixed(2)}"></span><strong>${n}<br><em>${m < 100 ? m.toFixed(1) : Math.round(m)} MiB</em></strong></div>`).join("");
}
