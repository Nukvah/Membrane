#!/usr/bin/env python3
"""Quiet native mockups for Membrane (light). Writes HTML into out/, rendered with headless Chrome."""
import os, random, sys

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")

I = {
 "play": "M8 5.5v13l10.5-6.5z", "pause": "M8.5 5.5v13M15.5 5.5v13",
 "trash": "M4.5 7h15M10 11v6M14 11v6M6.5 7l1 13h9l1-13M9.5 7V4.5h5V7",
 "search": "M11 5a6 6 0 1 0 0 12a6 6 0 1 0 0-12M20 20l-4.5-4.5", "plus": "M12 5v14M5 12h14",
 "close": "M6 6l12 12M18 6L6 18", "folder": "M3.5 7.5a2 2 0 0 1 2-2h4l2 2h7a2 2 0 0 1 2 2v7.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z",
 "file": "M7 3.5h7l4.5 4.5v12.5H7zM14 3.5V8h4.5", "check": "M5.5 12.5l4.5 4.5 8.5-9.5",
 "chev-l": "M14.5 6l-6 6 6 6",
 "chev-r": "M9.5 6l6 6-6 6", "chev-d": "M6 9.5l6 6 6-6", "down": "M12 4.5v14M6.5 13l5.5 5.5 5.5-5.5",
 "up": "M12 19.5v-14M6.5 11l5.5-5.5 5.5 5.5", "list": "M8.5 6h11M8.5 12h11M8.5 18h11M4.5 6h.01M4.5 12h.01M4.5 18h.01",
 "done": "M5 12l5 5 9-10", "alert": "M12 8v5M12 16.5h.01M12 3.5l9.5 16.5h-19z",
 "gear": "M12 9a3 3 0 1 0 0 6a3 3 0 1 0 0-6M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z",
 "bolt": "M13 2.5L4.5 13.5H12l-1 8 8.5-11H12z",
 "sort": "M4 7h11M4 12h8M4 17h5M17.5 5v14M14.5 16l3 3 3-3",
 "min": "M6 12h12", "max": "M6.5 6.5h11v11h-11z", "copy": "M9 9h10.5v10.5H9zM15 9V4.5H4.5V15H9",
 "link": "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1",
 "globe": "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18M3 12h18M12 3c2.5 2.5 3.5 5.5 3.5 9s-1 6.5-3.5 9c-2.5-2.5-3.5-5.5-3.5-9s1-6.5 3.5-9",
 "people": "M9 11a3.5 3.5 0 1 0 0-7a3.5 3.5 0 1 0 0 7M3 20c0-3.3 2.7-6 6-6s6 2.7 6 6M16 4.3a3.5 3.5 0 0 1 0 6.4M17.5 14.2c2.1.7 3.5 2.9 3.5 5.8",
 "star": "M12 4.5l2.35 4.75 5.25.77-3.8 3.7.9 5.23L12 16.48l-4.7 2.47.9-5.23-3.8-3.7 5.25-.77z",
 "pin": "M12 21s-6.5-5.6-6.5-11a6.5 6.5 0 0 1 13 0c0 5.4-6.5 11-6.5 11zM12 7.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5",
 "clock": "M12 3.5a8.5 8.5 0 1 0 0 17a8.5 8.5 0 1 0 0-17M12 7.5V12l3 2",
}

def ic(name, size=16, color="currentColor", sw=1.8):
    return (f'<svg width="{size}" height="{size}" viewBox="0 0 24 24" fill="none" stroke="{color}" stroke-width="{sw}" '
            f'stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="flex:none"><path d="{I[name]}"/></svg>')

CSS = """
@font-face{font-family:Figtree;src:url(Figtree.ttf);font-weight:300 900}
@font-face{font-family:AHM;src:url(AtkinsonHyperlegibleMono.ttf)}
:root{--ink:#18181B;--dim:#5F6168;--faint:#76787F;--line:#E7E7EA;--line2:#EFEFF1;--side:#F4F4F5;--insp:#FCFCFD;
--acc:#2459D6;--acc-soft:#EAF0FD;--acc-soft2:#DCE6FB;--up:#C2570C;--green:#15803D;--purple:#6D28D9;--field:#F1F1F3;--track:#E9E9EC}
*{box-sizing:border-box}
body{margin:0;background:#DEDEE3;font-family:Figtree,sans-serif;color:var(--ink);-webkit-font-smoothing:antialiased}
.n{font-family:AHM,monospace;font-size:.92em;letter-spacing:-.01em}
.win{position:relative;background:#fff;display:flex;overflow:hidden;border:1px solid #CFCFD5;border-radius:8px}
.side{width:196px;background:var(--side);border-right:1px solid var(--line);display:flex;flex-direction:column;flex:none}
.brand{height:40px;display:flex;align-items:center;gap:8px;padding:0 12px 0 14px;font-weight:700;font-size:13.5px}
.brand img{width:20px;height:20px}
.nav{padding:4px 8px;display:flex;flex-direction:column;gap:1px}
.ni{display:flex;align-items:center;gap:9px;height:28px;padding:0 8px;border-radius:6px;font-size:13px;color:var(--ink)}
.ni svg{color:var(--dim)}
.ni .c{margin-left:auto;font-size:11.5px;color:var(--faint)}
.ni.on{background:#E4E4E7;font-weight:600}.ni.on svg{color:var(--ink)}
.sec{font-size:11px;font-weight:600;color:var(--faint);padding:14px 16px 4px;letter-spacing:.02em}
.tot{border-top:1px solid var(--line);margin:0 8px;padding:10px 8px 8px;display:flex;flex-direction:column;gap:5px;font-size:12px;color:var(--dim)}
.tot div{display:flex;justify-content:space-between;align-items:center}
.main{flex:1;min-width:0;display:flex;flex-direction:column}
.bar{height:40px;display:flex;align-items:center;border-bottom:1px solid var(--line);flex:none}
.bar .t{font-weight:700;font-size:14px;padding-left:14px;margin-right:4px}
.bar .tc{font-size:12px;color:var(--faint);margin-right:10px}
.ib{width:28px;height:28px;border-radius:6px;display:flex;align-items:center;justify-content:center;color:var(--dim)}
.ib.hov{background:var(--field)}
.vsep{width:1px;height:18px;background:var(--line);margin:0 6px}
.sortb{height:28px;display:flex;align-items:center;gap:6px;padding:0 8px 0 7px;border-radius:6px;font-size:12.5px;color:var(--ink);border:1px solid var(--line);background:#fff}
.sortb svg{color:var(--dim)}
.sortb.open{border-color:#B9C8F0;background:var(--acc-soft)}
.srch{height:28px;width:200px;display:flex;align-items:center;gap:7px;padding:0 9px;border-radius:6px;background:var(--field);font-size:12.5px;color:var(--faint)}
.add{height:28px;display:flex;align-items:center;gap:5px;padding:0 11px 0 9px;border-radius:6px;background:var(--acc);color:#fff;font-size:12.5px;font-weight:600;margin-left:8px}
.wc{display:flex;margin-left:12px;align-self:stretch}
.wc div{width:44px;display:flex;align-items:center;justify-content:center;color:var(--dim)}
.wc .x.hov{background:#C42B1C;color:#fff}
.body{flex:1;min-height:0;display:flex}
.list{flex:1;min-width:0;overflow:hidden}
.row{display:flex;align-items:center;gap:10px;height:46px;padding:0 14px 0 12px;border-bottom:1px solid var(--line2)}
.row.sel{background:var(--acc-soft);box-shadow:inset 2px 0 0 var(--acc)}
.row .ri{width:26px;height:26px;border-radius:7px;background:var(--side);display:flex;align-items:center;justify-content:center;flex:none}
.row.sel .ri{background:var(--acc-soft2)}
.rm{flex:1;min-width:0;display:flex;flex-direction:column;gap:4px}
.l1{display:flex;align-items:baseline;gap:10px}
.nm{flex:1;min-width:0;font-size:13px;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.sz{font-size:12px;color:var(--dim)}
.pb{height:3px;border-radius:2px;background:var(--track)}.pb i{display:block;height:3px;border-radius:2px}
.l2{display:flex;align-items:center;font-size:11.5px;color:var(--dim);gap:0;white-space:nowrap}
.l2 .p{font-weight:600;min-width:34px}
.l2 .dt{margin:0 6px;color:#B4B6BC}
.l2 .r{margin-left:auto;display:flex;gap:12px}
.insp{width:420px;flex:none;border-left:1px solid var(--line);background:var(--insp);display:flex;flex-direction:column;min-height:0}
.ih{padding:12px 16px 0}
.ih .t{font-size:14.5px;font-weight:700;line-height:1.3}
.ih .s{font-size:12px;color:var(--dim);margin-top:2px}
.tabs{display:flex;margin:10px 16px 0;padding:2px;background:var(--field);border-radius:7px}
.tabs div{flex:1;text-align:center;height:24px;line-height:24px;font-size:12.5px;color:var(--dim);border-radius:5px}
.tabs .on{background:#fff;color:var(--ink);font-weight:600;box-shadow:0 1px 2px rgba(0,0,0,.08),0 0 0 .5px rgba(0,0,0,.06)}
.ib2{flex:1;min-height:0;padding:12px 16px;overflow:hidden;display:flex;flex-direction:column;gap:12px}
.kv{display:flex;flex-direction:column}
.kv div{display:flex;justify-content:space-between;align-items:center;height:24px;font-size:12.5px;border-bottom:1px solid var(--line2)}
.kv div:last-child{border-bottom:0}
.kv span:first-child{color:var(--dim)}
.cap{font-size:11px;font-weight:600;color:var(--faint);letter-spacing:.02em}
.card{border:1px solid var(--line);border-radius:8px;background:#fff}
.pill{font-size:11px;padding:1px 7px;border-radius:9px;font-weight:600}
.tbl{width:100%;border-collapse:collapse;font-size:12px}
.tbl th{font-size:11px;font-weight:600;color:var(--faint);text-align:left;padding:0 0 5px;border-bottom:1px solid var(--line)}
.tbl td{height:30px;border-bottom:1px solid var(--line2);padding:0}
.tbl .rt{text-align:right}
.flag{width:16px;height:11px;border-radius:2px;display:inline-block;vertical-align:middle;box-shadow:0 0 0 .5px rgba(0,0,0,.15)}
.chk{width:14px;height:14px;border-radius:4px;display:flex;align-items:center;justify-content:center;flex:none}
.chk.on{background:var(--acc)}.chk.off{border:1.5px solid #B4B6BC;background:#fff}
.menu{position:absolute;background:#fff;border:1px solid #DADADF;border-radius:9px;box-shadow:0 12px 32px -8px rgba(20,20,30,.28),0 2px 6px rgba(20,20,30,.08);padding:5px}
.mi{display:flex;align-items:center;gap:8px;height:28px;padding:0 8px;border-radius:5px;font-size:12.5px}
.mi.on{background:var(--acc-soft)}
.mi .k{margin-left:auto;font-size:11px;color:var(--faint)}
.seg{display:flex;padding:2px;background:var(--field);border-radius:6px}
.seg div{flex:1;display:flex;align-items:center;justify-content:center;gap:5px;height:24px;font-size:12px;color:var(--dim);border-radius:4px}
.seg .on{background:#fff;color:var(--ink);font-weight:600;box-shadow:0 1px 2px rgba(0,0,0,.08)}
.card i{display:block;border-radius:2px}
.card i:not([style*=height]){height:7px}
.note{position:absolute;font-size:12px;color:#3B3D44;background:#FFF7D6;border:1px solid #EEDC94;border-radius:6px;padding:6px 9px;line-height:1.35;box-shadow:0 2px 6px rgba(0,0,0,.08)}
"""

FLAGS = {
 "HU": "linear-gradient(#CE2939 33%,#fff 33% 66%,#477050 66%)",
 "DE": "linear-gradient(#000 33%,#DD0000 33% 66%,#FFCE00 66%)",
 "NL": "linear-gradient(#AE1C28 33%,#fff 33% 66%,#21468B 66%)",
 "FR": "linear-gradient(90deg,#0055A4 33%,#fff 33% 66%,#EF4135 66%)",
 "PL": "linear-gradient(#fff 50%,#DC143C 50%)",
 "AT": "linear-gradient(#ED2939 33%,#fff 33% 66%,#ED2939 66%)",
 "FI": "linear-gradient(90deg,transparent 30%,#002F6C 30% 45%,transparent 45%),linear-gradient(#fff 40%,#002F6C 40% 60%,#fff 60%)",
 "SE": "linear-gradient(90deg,transparent 30%,#FECC02 30% 45%,transparent 45%),linear-gradient(#006AA7 40%,#FECC02 40% 60%,#006AA7 60%)",
 "IT": "linear-gradient(90deg,#009246 33%,#fff 33% 66%,#CE2B37 66%)",
}
def flag(c): return f'<span class="flag" style="background:{FLAGS[c]}"></span>'

TORRENTS = [
 # name, size, pct, state, down, up, eta, peers, ratio
 ("Moonforge OS 25.04 desktop amd64.iso", "4.2 GB", 63, "dl", "8.4 MB/s", "320 KB/s", "3 min", "42/118", "0.08"),
 ("Mirelle Open Dataset v3", "22.6 GB", 18, "dl", "12.1 MB/s", "1.1 MB/s", "26 min", "88/240", "0.02"),
 ("Starfall Field Recordings (FLAC)", "1.8 GB", 100, "seed", "", "1.1 MB/s", "Done 3 Dec", "6/40", "2.40"),
 ("Kestrel Engine sample assets", "640 MB", 41, "paused", "", "", "", "0/22", "0.00"),
 ("Lumen Archive 2019–2024", "9.3 GB", 100, "seed", "", "0 B/s", "Done 28 Nov", "0/12", "1.02"),
 ("Harbor Night timelapse 8K", "3.1 GB", 0, "queued", "", "", "", "0/31", "0.00"),
 ("Tidewater talks, season 2", "1.2 GB", 77, "stalled", "", "", "", "0/4", "0.31"),
 ("Driftwood Sessions Vol. 3 (FLAC)", "2.7 GB", 100, "seed", "", "240 KB/s", "Done 6 Dec", "3/19", "0.86"),
 ("Quillmere public-domain audiobooks", "5.9 GB", 100, "done", "", "", "Done 2 Dec", "0/8", "1.50"),
 ("Cobalt Ridge 3D scans", "14.4 GB", 52, "dl", "4.2 MB/s", "96 KB/s", "41 min", "21/64", "0.11"),
 ("Northwind mirror, weekly", "780 MB", 100, "seed", "", "45 KB/s", "Done 5 Dec", "2/9", "3.12"),
 ("Saltmarsh birdsong archive", "1.1 GB", 9, "dl", "1.6 MB/s", "12 KB/s", "10 min", "14/30", "0.01"),
 ("Glasshouse photo set 2025", "6.3 GB", 100, "seed", "", "0 B/s", "Done 30 Nov", "0/17", "0.94"),
 ("Ember Valley lecture videos", "11.0 GB", 34, "paused", "", "", "", "0/45", "0.04"),
 ("Pinecrest maps, Europe tiles", "3.8 GB", 100, "done", "", "", "Done 1 Dec", "0/3", "0.66"),
 ("Oakhollow sample pack", "920 MB", 100, "seed", "", "18 KB/s", "Done 29 Nov", "1/6", "1.21"),
]
COL = {"dl": "var(--acc)", "seed": "var(--green)", "paused": "#8A8C93", "queued": "var(--purple)", "stalled": "var(--up)", "done": "var(--green)"}
ICONC = {"dl": "#2459D6", "seed": "#15803D", "paused": "#5F6168", "queued": "#6D28D9", "stalled": "#C2570C", "done": "#15803D"}
STATE = {"dl": "Downloading", "seed": "Seeding", "paused": "Paused", "queued": "Waiting in queue", "stalled": "No peers available", "done": "Completed"}

def row(t, sel=False):
    name, size, pct, st, dn, up, eta, peers, ratio = t
    c = COL[st]
    bits = []
    if dn: bits.append(f'<span style="color:var(--acc)">↓ <span class="n">{dn}</span></span>')
    if up and st in ("dl", "seed"): bits.append(f'<span style="color:var(--up)">↑ <span class="n">{up}</span></span>')
    left = f'<span class="p n" style="color:{c}">{pct}%</span><span>{STATE[st]}</span>'
    if st == "dl": left += f'<span class="dt">·</span><span><span class="n">{eta}</span> left</span>'
    elif eta: left += f'<span class="dt">·</span><span>{eta}</span>'
    right = "".join(bits) + f'<span title="peers">{ic("people",12,"#8C8E96",2)} <span class="n">{peers}</span></span><span>ratio <span class="n">{ratio}</span></span>'
    return (f'<div class="row{" sel" if sel else ""}"><div class="ri">{ic("file",15,ICONC[st])}</div><div class="rm">'
            f'<div class="l1"><div class="nm">{name}</div><div class="sz n">{size}</div></div>'
            f'<div class="pb"><i style="width:{max(pct,1)}%;background:{c}"></i></div>'
            f'<div class="l2">{left}<span class="r">{right}</span></div></div></div>')

def side():
    items = [("list","All torrents",16,True),("down","Downloading",4,False),("up","Seeding",6,False),("pause","Paused",2,False),
             ("done","Completed",8,False),("alert","Errors",1,False)]
    nav = "".join(f'<div class="ni{" on" if on else ""}">{ic(i,15)}<span>{t}</span><span class="c n">{c}</span></div>' for i,t,c,on in items)
    folders = "".join(f'<div class="ni">{ic("folder",15)}<span>{t}</span><span class="c n">{c}</span></div>' for t,c in [("Datasets",3),("OS images",2),("Audio",5),("Video",3)])
    return (f'<div class="side"><div class="brand"><img src="icon.png" alt="">Membrane</div>'
            f'<div class="nav">{nav}</div><div class="sec">FOLDERS</div><div class="nav">{folders}</div>'
            f'<div style="flex:1"></div>'
            f'<div class="tot"><div><span>Download</span><b class="n" style="color:var(--acc);font-weight:400">26.3 MB/s</b></div>'
            f'<div><span>Upload</span><b class="n" style="color:var(--up);font-weight:400">2.9 MB/s</b></div>'
            f'<div><span>Free space</span><b class="n" style="font-weight:400">212 GB</b></div>'
            f'<div><span>This month</span><b class="n" style="font-weight:400">412 GB <span style="color:var(--faint)">of 2 TB</span></b></div></div>'
            f'<div class="nav" style="padding-bottom:8px"><div class="ni">{ic("gear",15)}<span>Settings</span></div></div></div>')

def topbar(sort_open=False, close_hover=False, sort_label="Progress", w_insp=True):
    return (f'<div class="bar"><span class="t">All torrents</span><span class="tc n">16</span>'
            f'<div class="ib">{ic("play",15)}</div><div class="ib">{ic("pause",15)}</div><div class="ib">{ic("trash",15)}</div>'
            f'<div class="vsep"></div>'
            f'<div class="sortb{" open" if sort_open else ""}">{ic("sort",15)}<span style="color:var(--dim)">Sort:</span><span style="font-weight:600">{sort_label}</span>{ic("down",12,"#5F6168",2.2)}</div>'
            f'<div style="flex:1;align-self:stretch" title="drag area"></div>'
            f'<div class="srch">{ic("search",14,"#76787F")}Search torrents</div>'
            f'<div class="add">{ic("plus",14,"#fff",2.2)}Add</div>'
            f'<div class="wc"><div>{ic("min",15)}</div><div>{ic("max",14)}</div><div class="x{" hov" if close_hover else ""}">{ic("close",15)}</div></div></div>')

def flags_dots():
    random.seed(7)
    cols, rows = 40, 9
    n = cols * rows
    out = []
    peers = ["#2459D6", "#C2570C", "#6D28D9", "#0E7490"]
    for k in range(n):
        x = k / n
        r = random.random()
        if x < .55 and r < .93 or (x >= .55 and r < .35): s = "background:#7FA6EC"
        elif r < .97 and x > .45 and x < .8 and random.random() < .5: s = f"background:{random.choice(peers)}"
        else: s = "background:#fff;box-shadow:inset 0 0 0 1px #DADBE0"
        out.append(f'<i style="{s}"></i>')
    grid = f'<div style="display:grid;grid-template-columns:repeat({cols},7px);gap:2px">' + "".join(out) + '</div>'
    random.seed(3)
    bars = []
    for c in range(40):
        h = 4 + int(14 * abs(random.gauss(.6, .25)))
        rare = 30 <= c <= 33
        h = 4 if rare else min(h, 18)
        bars.append(f'<i style="height:{h}px;background:{"#E59A63" if rare else "#C9CBD1"};align-self:end"></i>')
    rar = f'<div style="display:grid;grid-template-columns:repeat({cols},7px);gap:2px;height:18px">' + "".join(bars) + '</div>'
    return grid, rar

def overview():
    grid, rar = flags_dots()
    legend = (f'<div style="display:flex;gap:12px;font-size:11px;color:var(--dim);align-items:center">'
              f'<span><i style="display:inline-block;width:8px;height:8px;border-radius:2px;background:#7FA6EC;vertical-align:-1px"></i> Have</span>'
              f'<span><i style="display:inline-block;width:8px;height:8px;border-radius:2px;background:#C2570C;vertical-align:-1px"></i> Arriving (peer colour)</span>'
              f'<span><i style="display:inline-block;width:8px;height:8px;border-radius:2px;box-shadow:inset 0 0 0 1px #DADBE0;vertical-align:-1px"></i> Missing</span>'
              f'<span style="margin-left:auto;color:var(--up)">Rare at 78%</span></div>')
    return f'''
<div style="display:flex;align-items:flex-end;gap:14px">
  <div><div class="n" style="font-size:30px;line-height:1;color:var(--acc)">63<span style="font-size:18px">%</span></div>
  <div style="font-size:12px;color:var(--dim);margin-top:4px"><span class="n">3 min</span> left · <span class="n">2.65</span> of <span class="n">4.2 GB</span></div></div>
  <div style="margin-left:auto;text-align:right;display:flex;flex-direction:column;gap:3px">
    <div style="font-size:13px;color:var(--acc)">↓ <span class="n">8.4 MB/s</span></div>
    <div style="font-size:13px;color:var(--up)">↑ <span class="n">320 KB/s</span></div></div>
</div>
<div class="card" style="padding:10px;display:flex;flex-direction:column;gap:6px">
  <div style="display:flex;justify-content:space-between;font-size:11.5px;color:var(--dim)"><span class="cap">PIECES</span><span><span class="n">1,078</span> of <span class="n">1,712</span> · <span class="n">2 MB</span> each</span></div>
  {grid}{rar}{legend}
</div>
<div class="kv">
 <div><span>Peers</span><span><span class="n">42</span> connected of <span class="n">118</span> · <span class="n">31</span> seeds</span></div>
 <div><span>Availability</span><span class="n">4.62</span></div>
 <div><span>Uploaded</span><span><span class="n">212 MB</span> · ratio <span class="n">0.08</span></span></div>
 <div><span>Wasted</span><span class="n">1.2 MB</span></div>
 <div><span>Added</span><span>Today <span class="n">18:02</span></span></div>
 <div><span>Save to</span><span style="color:var(--acc);display:flex;gap:5px;align-items:center">{ic("folder",13,"#2459D6")}D:\\Downloads\\OS images</span></div>
 <div><span>Info hash</span><span style="display:flex;gap:6px;align-items:center"><span class="n" style="color:var(--dim)">9f3a 71c0 … 4e2b c21e</span>{ic("copy",13,"#76787F")}</span></div>
</div>'''

def trackers():
    tr = [("udp://tracker.moonforge.example:6969", "Working", "#E3F2E8", "#166534", "31", "87", "12 min"),
          ("https://torrent.moonforge.example/announce", "Working", "#E3F2E8", "#166534", "29", "80", "28 min"),
          ("udp://open.demotracker.example:1337", "Updating", "#E8EEFB", "#1E4BB0", "–", "–", "now"),
          ("udp://tracker.oldmirror.example:80", "Error", "#FBE7E4", "#9A2B22", "–", "–", "4 min")]
    rows = "".join(f'''<div style="padding:7px 0;border-bottom:1px solid var(--line2)">
<div style="display:flex;align-items:center;gap:8px"><span style="flex:1;min-width:0;font-size:12.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis">{u}</span>
<span class="pill" style="background:{bg};color:{fg}">{s}</span></div>
<div style="display:flex;gap:14px;font-size:11.5px;color:var(--dim);margin-top:3px"><span>Seeds <span class="n" style="color:var(--ink)">{se}</span></span><span>Peers <span class="n" style="color:var(--ink)">{pe}</span></span>
<span style="margin-left:auto">{"Connection refused · retry in " if s=="Error" else "Next announce "}<span class="n">{nx}</span></span></div></div>''' for u,s,bg,fg,se,pe,nx in tr)
    src = "".join(f'<div style="flex:1;padding:8px 10px" class="card"><div style="font-size:11.5px;color:var(--dim)">{t}</div><div style="font-size:13px;margin-top:2px"><span class="n">{n}</span> peers</div></div>' for t,n in [("DHT","22"),("Peer exchange","9"),("Local network","0")])
    return f'''<div style="display:flex;align-items:center"><span class="cap">TRACKERS · 4</span><span style="margin-left:auto;font-size:12.5px;color:var(--acc);display:flex;gap:4px;align-items:center">{ic("plus",13,"#2459D6",2)}Add tracker</span></div>
<div style="margin-top:-6px">{rows}</div>
<div class="cap">OTHER SOURCES</div><div style="display:flex;gap:8px">{src}</div>'''

def peers():
    chips = "".join(f'<span style="display:inline-flex;align-items:center;gap:5px;height:24px;padding:0 8px;border-radius:12px;font-size:12px;{"background:var(--acc-soft);color:var(--acc);font-weight:600" if c=="All" else "background:var(--field)"}">{flag(c) if c!="All" else ""}{c} <span class="n" style="color:var(--faint)">{n}</span></span>'
                    for c,n in [("All","42"),("HU","9"),("DE","8"),("NL","6"),("FR","5"),("PL","4"),("FI","3")])
    ps = [("HU","Membrane 0.1","81.183.24.17","uTP",100,"2.1 MB/s","48 KB/s"),("DE","rqbit 9.1","91.64.112.8","TCP",100,"1.8 MB/s","0 B/s"),
          ("FI","Transmission 4.0","85.76.3.201","uTP",92,"1.3 MB/s","22 KB/s"),("NL","libtorrent 2.0","145.53.9.66","TCP",100,"940 KB/s","61 KB/s"),
          ("FR","qBittorrent 5.1","90.12.140.4","uTP",71,"610 KB/s","104 KB/s"),("PL","Deluge 2.2","83.24.77.150","TCP",100,"420 KB/s","0 B/s"),
          ("HU","Membrane 0.1","188.6.211.39","uTP",38,"180 KB/s","85 KB/s"),("DE","rqbit 9.1","79.199.4.12","TCP",100,"96 KB/s","0 B/s"),
          ("AT","Transmission 4.0","62.47.180.3","uTP",64,"40 KB/s","0 B/s"),("SE","libtorrent 2.0","78.72.15.200","TCP",12,"0 B/s","0 B/s"),
          ("IT","qBittorrent 5.1","79.42.8.91","uTP",100,"0 B/s","0 B/s")]
    trs = "".join(f'''<tr><td style="width:22px">{flag(c)}</td><td><div style="font-size:12px;line-height:1.2">{cl}</div><div class="n" style="font-size:10.5px;color:var(--faint)">{ip} · {tp}</div></td>
<td style="width:74px"><div style="display:flex;align-items:center;gap:5px"><div class="pb" style="width:34px"><i style="width:{h}%;background:{"var(--green)" if h==100 else "#7FA6EC"}"></i></div><span class="n" style="font-size:11px;color:var(--dim)">{h}%</span></div></td>
<td class="rt n" style="width:72px;color:var(--acc)">{d}</td><td class="rt n" style="width:66px;color:var(--up)">{u}</td></tr>''' for c,cl,ip,tp,h,d,u in ps)
    return f'''<div style="display:flex;flex-wrap:wrap;gap:5px">{chips}</div>
<table class="tbl"><tr><th></th><th>Client</th><th>Has</th><th class="rt">Down</th><th class="rt">Up</th></tr>{trs}</table>'''

def files():
    fs = [(0,"folder","moonforge-25.04/",True,"4.2 GB",63,"","open"),(1,"file","moonforge-25.04-desktop-amd64.iso",True,"4.18 GB",63,"Normal",""),
          (1,"file","SHA256SUMS",True,"1 KB",100,"High",""),(1,"file","SHA256SUMS.sig",True,"1 KB",100,"Normal",""),
          (1,"folder","extras/",None,"18.6 MB",40,"",""),(2,"file","release-notes.txt",True,"18 KB",100,"Normal",""),
          (2,"file","wallpapers.zip",False,"18.4 MB",0,"Skip",""),(2,"file","installer-guide.pdf",True,"212 KB",100,"Normal","")]
    rows = ""
    for d,k,n,chk,s,p,pr,o in fs:
        box = (f'<div class="chk on">{ic("check",11,"#fff",3)}</div>' if chk else
               f'<div class="chk on">{ic("min",11,"#fff",3)}</div>' if chk is None else '<div class="chk off"></div>')
        chev = ic("chev-d",12,"#76787F",2) if k=="folder" else '<span style="width:12px"></span>'
        prs = (f'<span style="font-size:11.5px;color:{"var(--up)" if pr=="High" else "var(--faint)" if pr=="Skip" else "var(--dim)"};display:flex;align-items:center;gap:2px;width:58px;justify-content:flex-end">{pr}{ic("chev-d",10,"#9A9CA3",2)}</span>' if pr else '<span style="width:58px"></span>')
        rows += f'''<div style="display:flex;align-items:center;gap:6px;height:28px;border-bottom:1px solid var(--line2);padding-left:{d*16}px;{"color:var(--faint)" if chk is False else ""}">
{chev}{box}{ic(k,14,"#76787F")}<span style="flex:1;min-width:0;font-size:12.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;{"font-weight:600" if k=="folder" else ""}">{n}</span>
<span class="n" style="font-size:11.5px;color:var(--dim);width:58px;text-align:right">{s}</span>
<div class="pb" style="width:36px"><i style="width:{max(p,1)}%;background:{"var(--green)" if p==100 else "var(--acc)"}"></i></div>{prs}</div>'''
    return f'''<div style="display:flex;gap:8px;align-items:center"><div class="srch" style="flex:1;width:auto">{ic("search",14,"#76787F")}Search files</div>
<span style="font-size:12px;color:var(--dim)"><span class="n">7</span> of <span class="n">8</span> files · <span class="n">4.20 GB</span></span></div><div>{rows}</div>'''

def speed():
    import math
    random.seed(11)
    W, H = 386, 170
    dn = []; up = []
    v = 7.0
    for i in range(121):
        v = max(1.5, min(9.9, v + random.gauss(0, .55)))
        dn.append(v); up.append(max(.05, .3 + random.gauss(0, .07)))
    def path(vals, top=12.0):
        pts = [(i * W / 120, H - vals[i] / top * H) for i in range(121)]
        return "M" + " L".join(f"{x:.1f},{y:.1f}" for x, y in pts)
    dp = path(dn); upth = path(up)
    grid = "".join(f'<line x1="0" x2="{W}" y1="{H*k/4:.1f}" y2="{H*k/4:.1f}" stroke="#EDEDF0"/>' for k in range(4))
    labels = "".join(f'<span class="n" style="position:absolute;right:4px;top:{H*k/4-1:.0f}px;font-size:10px;color:var(--faint)">{l}</span>' for k,l in enumerate(["12 MB/s","9","6","3"]))
    svg = (f'<svg width="{W}" height="{H}" style="display:block">{grid}<path d="{dp} L{W},{H} L0,{H}Z" fill="#2459D614"/>'
           f'<path d="{dp}" fill="none" stroke="#2459D6" stroke-width="1.6"/><path d="{upth}" fill="none" stroke="#C2570C" stroke-width="1.6"/>'
           f'<line x1="0" x2="{W}" y1="{H-10/12*H:.1f}" y2="{H-10/12*H:.1f}" stroke="#2459D6" stroke-dasharray="3 3" opacity=".5"/></svg>')
    return f'''<div style="display:flex;align-items:center;gap:14px">
<span style="font-size:13px;color:var(--acc)">↓ <span class="n">8.4 MB/s</span></span><span style="font-size:13px;color:var(--up)">↑ <span class="n">320 KB/s</span></span>
<div class="seg" style="margin-left:auto;width:150px"><div>1 min</div><div class="on">5 min</div><div>30 min</div></div></div>
<div class="card" style="padding:8px 8px 4px;position:relative">{svg}{labels}
<div style="display:flex;justify-content:space-between;font-size:10px;color:var(--faint);margin-top:3px"><span>5 min ago</span><span>now</span></div></div>
<div class="kv">
 <div><span>Average (5 min)</span><span><span class="n" style="color:var(--acc)">7.2 MB/s</span> · <span class="n" style="color:var(--up)">290 KB/s</span></span></div>
 <div><span>Peak</span><span><span class="n" style="color:var(--acc)">10.4 MB/s</span> · <span class="n" style="color:var(--up)">610 KB/s</span></span></div>
 <div><span>Torrent limit</span><span>↓ <span class="n">10 MB/s</span> · ↑ none <span style="color:var(--acc);margin-left:6px">Change</span></span></div>
 <div><span>Global limit</span><span>none</span></div>
</div>'''

TABS = {"Overview": overview, "Trackers": trackers, "Peers": peers, "Files": files, "Speed": speed}

def inspector(tab, w=420):
    t = "".join(f'<div class="{"on" if k==tab else ""}">{k}</div>' for k in TABS)
    return (f'<div class="insp" style="width:{w}px"><div class="ih"><div class="t">Moonforge OS 25.04 desktop amd64.iso</div>'
            f'<div class="s"><span style="color:var(--acc);font-weight:600">Downloading</span> · <span class="n">4.2 GB</span> · 7 of 8 files</div></div>'
            f'<div class="tabs">{t}</div><div class="ib2">{TABS[tab]()}</div></div>')

def window(W, H, tab="Overview", overlay="", sort_open=False, nrows=None, insp_w=420, sort_label="Progress"):
    rows = TORRENTS if nrows is None else TORRENTS[:nrows]
    lst = "".join(row(t, i == 0) for i, t in enumerate(rows))
    return (f'<div class="win" style="width:{W}px;height:{H}px">{side()}<div class="main">{topbar(sort_open, sort_label=sort_label)}'
            f'<div class="body"><div class="list">{lst}</div>{inspector(tab, insp_w)}</div></div>{overlay}</div>')

def sort_menu(x, y):
    items = ["Size", "Progress", "Status", "Down speed", "Up speed", "ETA · Done", "Peers", "Ratio"]
    rows = "".join(f'<div class="mi{" on" if k=="Progress" else ""}"><span style="width:14px">{ic("check",13,"#2459D6",2.4) if k=="Progress" else ""}</span>{k}</div>' for k in items)
    return (f'<div class="menu" style="left:{x}px;top:{y}px;width:212px"><div style="font-size:11px;font-weight:600;color:var(--faint);padding:5px 8px 4px">SORT BY</div>'
            f'{rows}<div style="height:1px;background:var(--line);margin:5px 2px"></div>'
            f'<div class="seg" style="margin:2px"><div>{ic("up",12,"currentColor",2.2)}Ascending</div><div class="on">{ic("down",12,"currentColor",2.2)}Descending</div></div></div>')

def add_dialog():
    fs = [(0,"folder","Mirelle-Open-Dataset-v4/",True,"31.0 GB"),(1,"file","images-train.tar",True,"24.2 GB"),(1,"file","images-val.tar",True,"5.9 GB"),
          (1,"file","labels.parquet",True,"820 MB"),(1,"folder","previews/",False,"64 MB"),(1,"file","LICENSE.txt",True,"4 KB")]
    tree = "".join(f'''<div style="display:flex;align-items:center;gap:7px;height:28px;padding:0 10px 0 {10+d*18}px;border-bottom:1px solid var(--line2)">
<div class="chk {"on" if c else "off"}">{ic("check",11,"#fff",3) if c else ""}</div>{ic(k,14,"#76787F")}
<span style="flex:1;font-size:12.5px;{"font-weight:600" if d==0 else ""}">{n}</span><span class="n" style="font-size:11.5px;color:var(--dim)">{s}</span></div>''' for d,k,n,c,s in fs)
    return f'''<div style="position:absolute;inset:0;background:rgba(24,24,27,.28)"></div>
<div style="position:absolute;left:50%;top:50%;transform:translate(-50%,-50%);width:540px;background:#fff;border-radius:10px;border:1px solid #D4D4DA;box-shadow:0 24px 60px -12px rgba(20,20,30,.4);overflow:hidden">
<div style="padding:16px 18px 0"><div style="font-size:15px;font-weight:700">Add torrent</div>
<div style="font-size:12px;color:var(--dim);margin-top:2px">Mirelle-Open-Dataset-v4 · <span class="n">31.0 GB</span> · 6 files</div></div>
<div style="padding:14px 18px;display:flex;flex-direction:column;gap:10px">
<div style="font-size:12px;font-weight:600">Save to</div>
<div style="display:flex;gap:8px"><div style="flex:1;height:30px;border:1px solid #D4D4DA;border-radius:6px;display:flex;align-items:center;gap:7px;padding:0 9px;font-size:12.5px">{ic("folder",14,"#76787F")}D:\\Downloads\\Datasets<span style="margin-left:auto">{ic("chev-d",12,"#76787F",2)}</span></div>
<div style="height:30px;border:1px solid #D4D4DA;border-radius:6px;padding:0 12px;display:flex;align-items:center;font-size:12.5px">Choose…</div></div>
<div style="display:flex;gap:6px;font-size:11.5px">{"".join(f'<span style="display:inline-flex;align-items:center;gap:4px;height:22px;padding:0 8px;border-radius:11px;background:var(--field);color:var(--dim)">{ic("star",11,"#C2570C",2)}{f}</span>' for f in ["Datasets","OS images","Audio"])}
<span style="margin-left:auto;color:var(--dim);align-self:center"><span class="n">212 GB</span> free · <span class="n">30.9 GB</span> selected</span></div>
<div style="border:1px solid var(--line);border-radius:8px;overflow:hidden">{tree}</div>
<div style="display:flex;flex-direction:column;gap:7px;font-size:12.5px;margin-top:2px">
<div style="display:flex;gap:8px;align-items:center"><div class="chk on">{ic("check",11,"#fff",3)}</div>Start downloading right away</div>
<div style="display:flex;gap:8px;align-items:center"><div class="chk off"></div>Download pieces in order</div></div></div>
<div style="display:flex;justify-content:flex-end;gap:8px;padding:12px 18px;border-top:1px solid var(--line);background:var(--insp)">
<div style="height:30px;border:1px solid #D4D4DA;border-radius:6px;padding:0 14px;display:flex;align-items:center;font-size:12.5px;background:#fff">Cancel</div>
<div style="height:30px;border-radius:6px;padding:0 14px;display:flex;align-items:center;font-size:12.5px;background:var(--acc);color:#fff;font-weight:600">Add 5 files</div></div></div>'''

def page(body, w, h, bg="#DEDEE3", pad=24):
    return (f'<!doctype html><html><head><meta charset="utf-8"><style>{CSS}</style></head>'
            f'<body style="background:{bg};width:{w}px;height:{h}px;overflow:hidden"><div style="padding:{pad}px">{body}</div></body></html>')

def write(name, html):
    with open(os.path.join(OUT, name + ".html"), "w") as f: f.write(html)

W, H = 1440, 900
write("1-main-overview", page(window(W, H, "Overview"), W + 48, H + 48))
write("2-sort-menu", page(window(W, H, "Overview", overlay=sort_menu(409, 36), sort_open=True), W + 48, H + 48))
for i, t in enumerate(["Trackers", "Peers", "Files", "Speed"]):
    write(f"{3+i}-{t.lower()}", page(window(W, H, t), W + 48, H + 48))
write("7-add-torrent", page(window(W, H, "Overview", overlay=add_dialog()), W + 48, H + 48))
# The smallest size the layout must hold: 1280x720 logical = 4K TV at 300 %, 1080p at 150 %, 1440p at 200 %.
write("8-min-1280x720", page(window(1280, 720, "Overview", insp_w=400), 1280 + 48, 720 + 48))

# Close-up of the title bar with hover state on close.
tb = (f'<div class="win" style="width:1440px;height:41px;border-radius:8px 8px 0 0"><div class="side" style="height:40px;border-bottom:1px solid var(--line)"><div class="brand"><img src="icon.png" alt="">Membrane</div></div>'
      f'<div class="main">{topbar(close_hover=True)}</div></div>')
write("9-titlebar", page(tb, 1488, 89))
