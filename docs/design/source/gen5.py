#!/usr/bin/env python3
"""Quiet native: Statistics, a page inside the window like Create torrent (light; gen_dark.py makes dark).

Built on the data cap's per-day counts (usage.toml), kept for past months too.
Download is the accent blue, upload the upload green, as everywhere else in the app.
"""
import os, random
from gen2 import CSS, ic, I, OUT
from gen3 import CSS3
from gen4 import CSS4, FONTS

I["file-plus"] = "M13.5 3.5H7v17h11V8zM13.5 3.5V8H18M12.5 11v6M9.5 14h6"
I["chart"] = "M4.5 19.5h15M7 16v-5M11 16V7M15 16v-7M19 16v-3"

CSS5 = """
.tiles{display:grid;grid-template-columns:repeat(4,1fr);border-top:1px solid var(--line2)}
.tile{padding:12px 18px 13px;border-left:1px solid var(--line2)}
.tile:first-child{border-left:0}
.tile .k{font-size:12.5px;color:var(--dim);display:flex;align-items:center;gap:6px}
.tile .v{font-size:22px;font-weight:500;margin-top:3px;letter-spacing:-.01em}
.tile .s{font-size:12px;color:var(--faint);margin-top:1px}
.key{display:inline-block;width:8px;height:8px;border-radius:2px;flex:none}
.step{display:flex;align-items:center;gap:2px;margin-left:auto}
.step .a{width:28px;height:28px;border-radius:7px;display:flex;align-items:center;justify-content:center;color:var(--dim)}
.step .a.dis{opacity:.35}
.step .m{font-size:13.5px;font-weight:500;min-width:104px;text-align:center}
.plot{position:relative;margin:0 18px}
.gl{position:absolute;left:0;right:0;height:1px;background:var(--line2)}
.gl span{position:absolute;right:100%;margin-right:8px;top:-7px;font-size:11px;color:var(--faint);white-space:nowrap}
.bars{position:absolute;left:0;right:0;bottom:0;display:grid;align-items:end}
.dy{display:flex;gap:2px;justify-content:center;align-items:flex-end;height:100%}
.dy i{display:block;width:var(--bw);border-radius:3px 3px 0 0;min-height:2px}
.dy.hov{background:var(--field);border-radius:4px}
.ax{display:flex;justify-content:space-between;font-size:11.5px;color:var(--faint);margin:6px 18px 0}
.tip{position:absolute;background:#fff;border:1px solid #DADADF;border-radius:9px;box-shadow:0 12px 32px -8px rgba(20,20,30,.28),0 2px 6px rgba(20,20,30,.08);padding:9px 11px;font-size:12.5px;line-height:1.55;white-space:nowrap;z-index:2}
.tip b{font-weight:500}
.cap-ln{position:absolute;left:0;right:0;border-top:1.5px dashed #9A9CA3}
.cap-ln span{position:absolute;right:0;top:-18px;font-size:11.5px;color:var(--dim);background:#fff;padding-left:6px}
.lg{display:flex;gap:16px;font-size:12px;color:var(--dim);align-items:center}
.lg span{display:flex;align-items:center;gap:6px}
.ln{font-size:12.5px;color:var(--acc);font-weight:500}
.top{display:flex;align-items:center;gap:12px;padding:9px 18px;border-top:1px solid var(--line2);min-height:48px}
.top .ri{width:28px;height:28px;border-radius:7px;background:var(--side);display:flex;align-items:center;justify-content:center;flex:none}
.top .nm{flex:1;min-width:0;font-size:13.5px;font-weight:500;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.top .mb{width:120px;height:4px;border-radius:2px;background:var(--track);flex:none}
.top .mb i{display:block;height:4px;border-radius:2px;background:var(--green)}
.top .u{width:74px;text-align:right;font-size:13px;font-weight:500}
.top .r{width:70px;text-align:right;font-size:12.5px;color:var(--dim)}
.kv2{display:grid;grid-template-columns:1fr 1fr;border-top:1px solid var(--line2)}
.kv2 div{display:flex;justify-content:space-between;align-items:center;height:42px;padding:0 18px;font-size:13.5px;border-bottom:1px solid var(--line2)}
.kv2 div:nth-child(odd){border-right:1px solid var(--line2)}
.kv2 div:nth-last-child(-n+2){border-bottom:0}
.kv2 span:first-child{color:var(--dim)}
.kv2 span:last-child{font-weight:500}
.empty{margin:0 18px 18px;height:150px;border-radius:10px;background:var(--insp);border:1px solid var(--line2);display:flex;flex-direction:column;align-items:center;justify-content:center;gap:6px;font-size:13px;color:var(--dim)}
"""

GB = 1.0

def side():
    items = [("list","All torrents",16),("down","Downloading",4),("up","Seeding",6),("pause","Paused",2),("done","Completed",8)]
    nav = "".join(f'<div class="ni">{ic(i,16)}<span>{t}</span><span class="c">{c}</span></div>' for i,t,c in items)
    tools = (f'<div class="ni">{ic("file-plus",16)}<span>Create torrent</span></div>'
             f'<div class="ni on">{ic("chart",16)}<span>Statistics</span></div>')
    fol = "".join(f'<div class="ni">{ic("folder",16)}<span>{t}</span><span class="c">{c}</span></div>' for t,c in [("Datasets",3),("OS images",2),("Audio",5),("Video",3)])
    return (f'<div class="side"><div class="brand"><img src="icon.png" alt="">Membrane</div>{nav}<div class="hr"></div>{tools}'
            f'<div class="sec">Folders</div>{fol}<div style="flex:1"></div>'
            f'<div class="tot"><div><span>Download</span><b style="color:var(--acc)">26.3 MB/s</b></div><div><span>Upload</span><b style="color:var(--green)">2.9 MB/s</b></div>'
            f'<div><span>Free space</span><b>212 GB</b></div><div><span>This month</span><b>386 GB <span style="color:var(--faint);font-weight:300">of 2 TB</span></b></div></div>'
            f'<div class="ni" style="margin:6px 0 10px">{ic("gear",16)}<span>Settings</span></div></div>')

def fmt(gb):
    return f"{gb/1000:.2f} TB" if gb >= 1000 else (f"{gb:.1f} GB" if gb < 10 else f"{gb:.0f} GB")

DAYS = ["Mon","Tue","Wed","Thu","Fri","Sat","Sun"]

def month_days():
    """December 2026 so far: the 1st to the 8th (a Tuesday)."""
    random.seed(11)
    out = []
    for d in range(31):
        if d < 8:
            dn = random.choice([18, 24, 31, 44, 52, 27, 61, 35])
            up = dn * random.uniform(.25, .55)
            out.append((dn, up))
        else:
            out.append(None)
    out[2] = (64.0, 21.4)   # busiest day, the one hovered
    out[7] = (12.0, 4.1)    # today, still counting
    return out

def day_chart(days, hover=2, height=150, top=80):
    n = len(days)
    ticks = [0, 20, 40, 60, 80]
    gl = "".join(f'<div class="gl" style="bottom:{t/top*height}px">' + (f'<span>{t} GB</span>' if t else '<span>0</span>') + '</div>' for t in ticks)
    cols = []
    for i, d in enumerate(days):
        if d is None:
            cols.append('<div class="dy"></div>')
            continue
        dn, up = d
        cls = "dy hov" if i == hover else "dy"
        cols.append(f'<div class="{cls}"><i style="height:{dn/top*height:.1f}px;background:var(--acc)"></i><i style="height:{up/top*height:.1f}px;background:var(--green)"></i></div>')
    bars = f'<div class="bars" style="grid-template-columns:repeat({n},1fr);gap:4px;height:{height}px;--bw:7px">{"".join(cols)}</div>'
    tip = ""
    if hover is not None:
        dn, up = days[hover]
        x = 58 + (hover + .5) / n * 644 + 14
        tip = (f'<div class="tip" style="left:{x+16:.0f}px;top:64px">'
               f'<div style="color:var(--dim)">Thu 3 Dec</div>'
               f'<div style="display:flex;align-items:center;gap:7px"><i class="key" style="background:var(--acc)"></i>Downloaded <b style="margin-left:auto;padding-left:14px">{fmt(dn)}</b></div>'
               f'<div style="display:flex;align-items:center;gap:7px"><i class="key" style="background:var(--green)"></i>Uploaded <b style="margin-left:auto;padding-left:14px">{fmt(up)}</b></div></div>')
    return f'<div class="plot" style="height:{height}px;margin-left:58px">{gl}{bars}</div>{tip}'

def this_month():
    days = month_days()
    dn = sum(d[0] for d in days if d); up = sum(d[1] for d in days if d)
    tiles = (f'<div class="tiles">'
             f'<div class="tile"><div class="k"><i class="key" style="background:var(--acc)"></i>Downloaded</div><div class="v">{fmt(dn)}</div><div class="s">about {fmt(dn/8)} a day</div></div>'
             f'<div class="tile"><div class="k"><i class="key" style="background:var(--green)"></i>Uploaded</div><div class="v">{fmt(up)}</div><div class="s">about {fmt(up/8)} a day</div></div>'
             f'<div class="tile"><div class="k">Ratio</div><div class="v">{up/dn:.2f}</div><div class="s">uploaded ÷ downloaded</div></div>'
             f'<div class="tile"><div class="k">Busiest day</div><div class="v">{fmt(64+21.4)}</div><div class="s">Thursday 3 December</div></div></div>')
    head = (f'<div class="gh"><div><div class="t">December 2026</div><div class="d">Day by day, counted the same way as the data cap</div></div>'
            f'<div class="step"><div class="a">{ic("chev-l",16)}</div><div class="a dis">{ic("chev-r",16)}</div></div></div>')
    chart = (f'<div style="position:relative;padding:18px 0 4px;border-top:1px solid var(--line2)">'
             f'<div class="lg" style="margin:0 18px 14px 58px"><span><i class="key" style="background:var(--acc)"></i>Downloaded</span><span><i class="key" style="background:var(--green)"></i>Uploaded</span>'
             f'<span style="margin-left:auto;color:var(--faint)">Today is still counting</span></div>'
             f'{day_chart(days)}<div style="position:relative;height:18px;margin:6px 18px 0 58px;font-size:11.5px;color:var(--faint)">' + "".join(f'<span style="position:absolute;left:{(d-.5)/31*100:.2f}%;transform:translateX(-50%){";color:var(--ink);font-weight:500" if d==8 else ""}">{d}</span>' for d in (1,8,15,22,31)) + '</div></div>')
    cap = (f'<div class="sr" style="min-height:46px"><div class="l" style="font-size:13px;color:var(--dim)">'
           f'Data cap: <span style="display:inline;color:var(--ink);font-weight:500;font-size:13px;margin:0">{fmt(dn+up)}</span> of 2 TB used · resets in 23 days · on pace for {fmt((dn+up)/8*31)}</div>'
           f'<span class="ln">Data cap settings</span></div>')
    return f'<div class="grp">{head}{tiles}{chart}{cap}</div>'

MONTHS = [("Jan",0,0),("Feb",0,0),("Mar",0,0),("Apr",0,0),("May",0,0),("Jun",610,180),("Jul",1240,410),("Aug",980,520),
          ("Sep",1420,460),("Oct",760,390),("Nov",1310,560),("Dec",328,113)]

def by_month(empty=False):
    head = (f'<div class="gh"><div><div class="t">By month</div><div class="d">The last 12 months · click a month to see its days</div></div>'
            f'<div class="segc" style="margin-left:auto"><div class="on">12 months</div><div>All</div></div></div>')
    if empty:
        return (f'<div class="grp">{head}<div class="empty">{ic("chart",22,"#8C8E96",1.6)}'
                f'<div>Past months show up here once December is over.</div>'
                f'<div style="font-size:12px;color:var(--faint)">Membrane counts from 1 December 2026.</div></div></div>')
    top, h = 2000, 150
    gl = "".join(f'<div class="gl" style="bottom:{t/top*h}px"><span>{("0" if not t else fmt(t))}</span></div>' for t in [0, 500, 1000, 1500])
    cols = []
    for m, dn, up in MONTHS:
        if not dn:
            cols.append('<div class="dy"></div>')
        else:
            cols.append(f'<div class="dy"><i style="height:{dn/top*h:.1f}px;background:var(--acc)"></i><i style="height:{up/top*h:.1f}px;background:var(--green)"></i></div>')
    bars = f'<div class="bars" style="grid-template-columns:repeat(12,1fr);gap:10px;height:{h}px;--bw:16px">{"".join(cols)}</div>'
    capl = f'<div class="cap-ln" style="bottom:{2000/top*h - 1}px"><span>Cap 2 TB</span></div>'
    ax = "".join(f'<span style="flex:1;text-align:center{";color:var(--ink);font-weight:500" if m=="Dec" else ""}">{m}</span>' for m,_,_ in MONTHS)
    note = '<div style="position:absolute;left:58px;bottom:62px;width:200px;font-size:12px;color:var(--faint);line-height:1.4">Not counted yet</div>'
    return (f'<div class="grp">{head}<div style="position:relative;padding:26px 0 14px;border-top:1px solid var(--line2)">'
            f'<div class="plot" style="height:{h}px;margin-left:58px">{gl}{capl}{bars}</div>{note}'
            f'<div style="display:flex;margin:6px 18px 0 58px;font-size:11.5px;color:var(--faint);gap:10px">{ax}</div></div></div>')

def all_time():
    rows = [("Downloaded", "6.65 TB"), ("Uploaded", "2.63 TB"), ("Ratio", "0.40"), ("Torrents added", "214"),
            ("Finished downloading", "196"), ("Counting since", "1 June 2026")]
    kv = "".join(f'<div><span>{k}</span><span>{v}</span></div>' for k, v in rows)
    return f'<div class="grp"><div class="gh"><div><div class="t">All time</div><div class="d">Everything Membrane has counted on this computer</div></div></div><div class="kv2">{kv}</div></div>'

TOP = [("Starfall Field Recordings (FLAC)", 412, 2.40, "folder"), ("Northwind mirror, weekly", 238, 3.12, "file"),
       ("Lumen Archive 2019–2024", 196, 1.02, "folder"), ("Quillmere public-domain audiobooks", 141, 1.50, "folder"),
       ("Oakhollow sample pack", 109, 1.21, "file")]

def shared_most():
    rows = "".join(f'<div class="top"><div class="ri">{ic(i,15,"#16A34A")}</div><div class="nm">{n}</div>'
                   f'<div class="mb"><i style="width:{u/TOP[0][1]*100:.0f}%"></i></div><div class="u">{fmt(u)}</div><div class="r">ratio {r:.2f}</div></div>'
                   for n, u, r, i in TOP)
    return (f'<div class="grp"><div class="gh"><div><div class="t">Shared the most</div><div class="d">Uploaded by each torrent in your list, all time</div></div>'
            f'<div class="segc" style="margin-left:auto"><div class="on">Uploaded</div><div>Ratio</div></div></div>{rows}</div>')

def window(W, H, empty=False, scroll=0):
    bar = (f'<div class="bar" style="padding-right:0"><span class="t">Statistics</span><div style="flex:1"></div>'
           f'<div style="display:flex;align-self:stretch;margin-left:12px">{"".join(f"<div style=\"width:46px;display:flex;align-items:center;justify-content:center;color:var(--dim)\">{ic(i,s)}</div>" for i,s in [("min",15),("max",13),("close",15)])}</div></div>')
    body = this_month() + by_month(empty) + all_time() + shared_most()
    return (f'<div class="win" style="width:{W}px;height:{H}px">{side()}<div class="main" style="display:flex;flex-direction:column">{bar}'
            f'<div class="set" style="flex:1;min-height:0"><div class="col" style="margin-top:-{scroll}px">{body}</div></div></div></div>')

def page(b, w, h):
    return f'<!doctype html><html><head><meta charset="utf-8"><style>{FONTS}{CSS}{CSS3}{CSS4}{CSS5}</style></head><body style="width:{w}px;height:{h}px;overflow:hidden"><div style="padding:24px">{b}</div></body></html>'

for name, kw, (w, h) in [("v2-statistics", {}, (1440, 900)),
                          ("v2-statistics-scrolled", {"scroll": 560}, (1440, 900)),
                          ("v2-statistics-new", {"empty": True}, (1440, 900)),
                          ("v2-statistics-1280x720", {}, (1232, 672))]:
    with open(os.path.join(OUT, name + ".html"), "w") as f:
        f.write(page(window(w, h, **kw), w + 48, h + 48))
