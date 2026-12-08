#!/usr/bin/env python3
"""Quiet native: Create torrent, a page inside the window like All torrents (light; gen_dark.py makes dark)."""
import os
from gen2 import CSS, ic, I, OUT
from gen3 import CSS3, num

I["file-plus"] = "M13.5 3.5H7v17h11V8zM13.5 3.5V8H18M12.5 11v6M9.5 14h6"
I["drop"] = "M12 15V4.5M7.5 9L12 4.5 16.5 9M4.5 14.5v4a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2v-4"

CSS4 = """
.hr{height:1px;background:var(--line);margin:8px 10px}
.btn{height:32px;border:1px solid #D4D4DA;border-radius:8px;display:inline-flex;align-items:center;gap:7px;padding:0 13px;font-size:13px;background:#fff;white-space:nowrap}
.btn.pri{background:var(--acc);border-color:var(--acc);color:#fff;font-weight:500}
.btn.dis{opacity:.45}
.ta{border:1px solid #D4D4DA;border-radius:8px;background:#fff;padding:8px 10px;font-size:13px;line-height:1.6;min-height:84px}
.ta .ph{color:var(--faint)}
.fld{height:32px;border:1px solid #D4D4DA;border-radius:8px;background:#fff;display:flex;align-items:center;padding:0 10px;font-size:13px;width:320px}
.foot{position:sticky;bottom:0;border-top:1px solid var(--line);background:var(--insp);padding:12px 0;display:flex;justify-content:center;flex:none}
.foot .in{width:720px;display:flex;align-items:center;gap:12px}
"""

def side():
    items = [("list","All torrents",16),("down","Downloading",4),("up","Seeding",6),("pause","Paused",2),("done","Completed",8)]
    nav = "".join(f'<div class="ni">{ic(i,16)}<span>{t}</span><span class="c">{c}</span></div>' for i,t,c in items)
    create = f'<div class="ni on">{ic("file-plus",16)}<span>Create torrent</span></div>'
    fol = "".join(f'<div class="ni">{ic("folder",16)}<span>{t}</span><span class="c">{c}</span></div>' for t,c in [("Datasets",3),("OS images",2),("Audio",5),("Video",3)])
    return (f'<div class="side"><div class="brand"><img src="icon.png" alt="">Membrane</div>{nav}<div class="hr"></div>{create}'
            f'<div class="sec">Folders</div>{fol}<div style="flex:1"></div>'
            f'<div class="tot"><div><span>Download</span><b style="color:var(--acc)">26.3 MB/s</b></div><div><span>Upload</span><b style="color:var(--up)">2.9 MB/s</b></div>'
            f'<div><span>Free space</span><b>212 GB</b></div><div><span>This month</span><b>412 GB <span style="color:var(--faint);font-weight:300">of 2 TB</span></b></div></div>'
            f'<div class="ni" style="margin:6px 0 10px">{ic("gear",16)}<span>Settings</span></div></div>')

def sw(on): return f'<div class="sw{" on" if on else ""}"></div>'

def source(filled):
    if not filled:
        return f"""<div class="grp"><div class="gh"><div><div class="t">What to share</div><div class="d">A single file, or a folder with everything inside it</div></div></div>
<div style="margin:0 18px 18px;border:1.5px dashed #D4D4DA;border-radius:10px;height:150px;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:10px;background:var(--insp)">
{ic("drop",26,"#7C7E86",1.6)}<div style="font-size:13.5px;color:var(--dim)">Drop a file or folder here</div>
<div style="display:flex;gap:8px"><div class="btn">{ic("file",14,"#5F6168")}Choose file…</div><div class="btn">{ic("folder",14,"#5F6168")}Choose folder…</div></div></div></div>"""
    return f"""<div class="grp"><div class="gh"><div><div class="t">What to share</div><div class="d">A single file, or a folder with everything inside it</div></div></div>
<div class="sr"><div style="width:36px;height:36px;border-radius:8px;background:var(--side);display:flex;align-items:center;justify-content:center;flex:none">{ic("folder",18,"#2459D6")}</div>
<div class="l"><b>Starfall Field Recordings</b><span>24 files · 1.8 GB · D:\\Music\\Starfall Field Recordings</span></div>
<div class="btn">Change…</div></div>
<div class="sr"><div class="l"><b>Name</b><span>Shown to everyone who adds it</span></div><div class="fld">Starfall Field Recordings</div></div>
<div class="sr"><div class="l"><b>Piece size</b><span>Auto picks about 1,500 pieces</span></div>{num("Auto · 2 MB", "", None)}</div></div>"""

def trackers(filled):
    lines = ('udp://tracker.moonforge.example:6969<br>https://torrent.moonforge.example/announce' if filled
             else '<span class="ph">One tracker per line. Empty is fine: peers still find it through DHT.</span>')
    return f"""<div class="grp"><div class="gh"><div><div class="t">Trackers</div><div class="d">Where peers look for each other</div></div></div>
<div style="padding:0 18px 14px"><div class="ta">{lines}</div></div>
<div class="sr"><div class="l"><b>Private</b><span>Only the trackers above, no DHT or peer exchange</span></div>{sw(False)}</div></div>"""

def details(filled):
    c = "Recorded on the coast, spring 2025" if filled else '<span style="color:var(--faint)">Optional</span>'
    return f"""<div class="grp"><div class="gh"><div class="t">After creating</div></div>
<div class="sr"><div class="l"><b>Comment</b><span>Stored in the .torrent file</span></div><div class="fld">{c}</div></div>
<div class="sr"><div class="l"><b>Start seeding right away</b><span>Adds it to your list from the files where they are</span></div>{sw(True)}</div></div>"""

def foot(state):
    if state == "empty":
        left = '<span style="font-size:12.5px;color:var(--faint)">Choose a file or folder first</span>'
        btns = '<div class="btn pri dis">Create torrent…</div>'
    else:
        left = (f'<div style="flex:1;display:flex;flex-direction:column;gap:5px"><div style="display:flex;font-size:12.5px;color:var(--dim)">'
                f'<span>Reading pieces · <span style="color:var(--ink);font-weight:500">1.1 GB</span> of 1.8 GB</span><span style="margin-left:auto">about 20 s left</span></div>'
                f'<div class="pb"><i style="width:61%;background:var(--acc)"></i></div></div>')
        btns = '<div class="btn">Cancel</div><div class="btn pri dis">Create torrent…</div>'
    return f'<div class="foot"><div class="in">{left}<div style="{"margin-left:auto;" if state=="empty" else ""}display:flex;gap:8px">{btns}</div></div></div>'

def window(W, H, state="busy"):
    filled = state != "empty"
    bar = (f'<div class="bar" style="padding-right:0"><span class="t">Create torrent</span><div style="flex:1"></div>'
           f'<div style="display:flex;align-self:stretch;margin-left:12px">{"".join(f"<div style=\"width:46px;display:flex;align-items:center;justify-content:center;color:var(--dim)\">{ic(i,s)}</div>" for i,s in [("min",15),("max",13),("close",15)])}</div></div>')
    body = source(filled) + trackers(filled) + details(filled)
    return (f'<div class="win" style="width:{W}px;height:{H}px">{side()}<div class="main" style="display:flex;flex-direction:column">{bar}'
            f'<div class="set" style="flex:1;min-height:0"><div class="col">{body}</div></div>{foot(state)}</div></div>')

FONTS = "".join(
    f"@font-face{{font-family:Funnel;src:url(../../../../../crates/membrane-app/ui/fonts/FunnelSans-{n}.ttf);font-weight:{w}}}"
    for n, w in [("Light", 300), ("Regular", 400), ("Medium", 500), ("SemiBold", 600), ("Bold", 700)])

def page(b, w, h):
    return f'<!doctype html><html><head><meta charset="utf-8"><style>{FONTS}{CSS}{CSS3}{CSS4}</style></head><body style="width:{w}px;height:{h}px;overflow:hidden"><div style="padding:24px">{b}</div></body></html>'

for name, st in [("v2-create-torrent", "busy"), ("v2-create-torrent-empty", "empty")]:
    with open(os.path.join(OUT, name + ".html"), "w") as f: f.write(page(window(1440, 900, st), 1488, 948))
