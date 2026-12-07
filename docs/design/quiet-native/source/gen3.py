#!/usr/bin/env python3
"""Quiet native: Settings › Speed & data (light, Funnel Sans)."""
import os
import gen2
from gen2 import CSS, ic, OUT

CSS3 = """
.sw{width:34px;height:20px;border-radius:10px;background:#D4D4D8;position:relative;flex:none}
.sw::after{content:"";position:absolute;left:2px;top:2px;width:16px;height:16px;border-radius:8px;background:#fff;box-shadow:0 1px 2px rgba(0,0,0,.2)}
.sw.on{background:var(--acc)}.sw.on::after{left:16px}
.set{flex:1;min-width:0;overflow:hidden;display:flex;justify-content:center}
.col{width:720px;padding:22px 0 30px;display:flex;flex-direction:column;gap:22px}
.grp{border:1px solid var(--line);border-radius:12px;background:#fff}
.gh{display:flex;align-items:center;gap:10px;padding:14px 18px}
.gh .t{font-size:14.5px;font-weight:600}
.gh .d{font-size:12.5px;color:var(--dim)}
.sr{display:flex;align-items:center;gap:14px;padding:11px 18px;border-top:1px solid var(--line2);min-height:52px}
.sr .l{flex:1;min-width:0}
.sr .l b{display:block;font-size:13.5px;font-weight:500}
.sr .l span{display:block;font-size:12.5px;color:var(--dim);margin-top:1px}
.num{height:32px;border:1px solid #D4D4DA;border-radius:8px;display:flex;align-items:center;font-size:13.5px;background:#fff}
.num .v{padding:0 10px;min-width:54px;font-weight:500}
.num .u{border-left:1px solid var(--line);height:100%;display:flex;align-items:center;gap:3px;padding:0 8px;color:var(--dim);font-size:12.5px}
.segc{display:flex;padding:2px;background:var(--field);border-radius:8px}
.segc div{height:28px;display:flex;align-items:center;padding:0 12px;font-size:12.5px;color:var(--dim);border-radius:6px}
.segc .on{background:#fff;color:var(--ink);font-weight:500;box-shadow:0 1px 2px rgba(0,0,0,.08)}
.sl{position:relative;height:16px;flex:1}
.sl .tr{position:absolute;left:0;right:0;top:7px;height:3px;border-radius:2px;background:var(--track)}
.sl .fi{position:absolute;left:0;top:7px;height:3px;border-radius:2px}
.sl .kn{position:absolute;top:0;width:16px;height:16px;border-radius:8px;background:#fff;box-shadow:0 0 0 1px #C9CBD1,0 1px 3px rgba(0,0,0,.15)}
.day{display:inline-flex;width:30px;height:28px;align-items:center;justify-content:center;border-radius:7px;font-size:12.5px;background:var(--field);color:var(--dim)}
.day.on{background:var(--acc);color:#fff;font-weight:500}
.sn{display:flex;align-items:center;gap:10px;height:30px;padding:0 10px;border-radius:7px;font-size:13.5px}
.sn svg{color:var(--dim)}
.sn.on{background:#E4E4E7;font-weight:500}.sn.on svg{color:var(--ink)}
"""

def num(v, u, w=None):
    return f'<div class="num"><span class="v" style="{f"min-width:{w}px" if w else ""}">{v}</span><span class="u">{u}{ic("chev-d",10,"#7C7E86",2)}</span></div>' if u else f'<div class="num"><span class="v">{v}</span></div>'

def side(page="Speed & data"):
    items = [("bolt","Speed & data",page=="Speed & data"),("gear","General",page=="General"),("list","About",page=="About")]
    nav = "".join(f'<div class="sn{" on" if on else ""}">{ic(i,16)}<span>{t}</span></div>' for i,t,on in items)
    return (f'<div class="side"><div class="brand"><img src="icon.png" alt="">Membrane</div>'
            f'<div class="sn" style="color:var(--dim);margin-bottom:6px">{ic("chev-l",14)}<span>Back to torrents</span></div>'
            f'<div class="sec" style="padding-top:6px">Settings</div>{nav}<div style="flex:1"></div>'
            f'<div style="font-size:12px;color:var(--faint);padding:12px 10px 14px;line-height:1.45;border-top:1px solid var(--line)">Changes apply right away.</div></div>')

def days_chart():
    import random
    random.seed(4)
    bars = []
    for d in range(31):
        if d < 7:
            dn = random.randint(18, 46); up = random.randint(6, 18)
            bars.append(f'<div style="display:flex;flex-direction:column;justify-content:flex-end;gap:1px;height:56px"><i style="display:block;height:{up}px;background:#E59A63;border-radius:2px 2px 0 0"></i><i style="display:block;height:{dn}px;background:var(--acc);border-radius:0 0 2px 2px"></i></div>')
        else:
            bars.append('<div style="display:flex;flex-direction:column;justify-content:flex-end;height:56px"><i style="display:block;height:2px;background:#E4E4E7;border-radius:1px"></i></div>')
    return f'<div style="display:grid;grid-template-columns:repeat(31,1fr);gap:4px;align-items:end">{"".join(bars)}</div>'

def body():
    cap = f'''<div class="grp">
<div class="gh"><div><div class="t">Monthly data cap</div><div class="d">Pauses or slows Membrane before your internet plan runs out</div></div><div style="margin-left:auto" class="sw on"></div></div>
<div style="padding:4px 18px 16px">
 <div style="display:flex;align-items:baseline;gap:8px"><span style="font-size:30px;font-weight:600;letter-spacing:-.01em">412 GB</span><span style="font-size:14px;color:var(--dim)">of 2 TB used</span>
 <span style="margin-left:auto;font-size:12.5px;color:var(--dim)">1–31 Dec · resets in 24 days · on pace for 1.6 TB</span></div>
 <div style="position:relative;margin-top:12px;height:8px;border-radius:4px;background:var(--track);display:flex;overflow:hidden"><i style="width:14.6%;background:var(--acc)"></i><i style="width:6%;background:#E59A63"></i></div>
 <div style="position:relative;height:0"><i style="position:absolute;left:80%;top:-11px;width:2px;height:14px;background:var(--ink);border-radius:1px"></i></div>
 <div style="display:flex;gap:16px;font-size:12px;color:var(--dim);margin-top:8px;align-items:center">
  <span><i style="display:inline-block;width:8px;height:8px;border-radius:2px;background:var(--acc);margin-right:5px"></i>Downloaded 292 GB</span>
  <span><i style="display:inline-block;width:8px;height:8px;border-radius:2px;background:#E59A63;margin-right:5px"></i>Uploaded 120 GB</span>
  <span style="margin-left:auto">▏Warn at 80 %</span></div>
 <div style="margin-top:14px">{days_chart()}</div>
 <div style="display:flex;justify-content:space-between;font-size:11.5px;color:var(--faint);margin-top:4px"><span>1 Dec</span><span>31 Dec</span></div>
</div>
<div class="sr"><div class="l"><b>Cap</b><span>Counted from the 1st of each month</span></div>{num("2","TB",40)}</div>
<div class="sr"><div class="l"><b>When the cap is reached</b></div><div class="segc"><div class="on">Pause all</div><div>Slow to 1 MB/s</div><div>Only notify</div></div></div>
<div class="sr"><div class="l"><b>Count uploads</b><span>Most plans count both directions</span></div><div class="sw on"></div></div>
</div>'''
    def lim(name, col, v, u, pct, now, on=True):
        return f'''<div class="sr" style="min-height:64px"><div class="l" style="flex:none;width:190px"><b>{name}</b><span>now <b style="display:inline;color:{col};font-weight:500;font-size:12.5px">{now}</b></span></div>
<div class="sl"><div class="tr"></div><div class="fi" style="width:{pct}%;background:{col}"></div><div class="kn" style="left:calc({pct}% - 8px)"></div></div>
{num(v,u,44)}<div class="sw{" on" if on else ""}"></div></div>'''
    limits = f'''<div class="grp"><div class="gh"><div><div class="t">Speed limits</div><div class="d">For all torrents together. A torrent can have its own limit in Torrent options.</div></div></div>
{lim("Download limit","var(--acc)","25","MB/s",78,"8.4 MB/s")}{lim("Upload limit","var(--up)","5","MB/s",64,"320 KB/s")}</div>'''
    days = "".join(f'<span class="day{" on" if i<5 else ""}">{d}</span>' for i,d in enumerate("MTWTFSS"))
    sched = f'''<div class="grp"><div class="gh"><div><div class="t">Scheduled limits</div><div class="d">Use other limits during these hours, for example while you work</div></div><div style="margin-left:auto" class="sw on"></div></div>
<div class="sr"><div class="l"><b>Hours</b></div>{num("08:00","")}<span style="color:var(--dim);font-size:13px">to</span>{num("18:00","")}</div>
<div class="sr"><div class="l"><b>Days</b></div><div style="display:flex;gap:4px">{days}</div></div>
<div class="sr"><div class="l"><b>Limits during these hours</b></div><span style="color:var(--acc)">↓</span>{num("2","MB/s",36)}<span style="color:var(--up);margin-left:4px">↑</span>{num("256","KB/s",36)}</div></div>'''
    conn = f'''<div class="grp"><div class="gh"><div><div class="t">Connections</div></div></div>
<div class="sr"><div class="l"><b>Peers per torrent</b><span>Default 100</span></div>{num("100","")}</div>
<div class="sr"><div class="l"><b>Total connections</b><span>Shared by all torrents · default 500</span></div>{num("500","")}</div>
<div class="sr"><div class="l"><b>Active downloads</b><span>Others wait in the queue · 0 runs all</span></div>{num("3","")}</div></div>'''
    return cap + limits + sched + conn

def general_body():
    def sw(on): return f'<div class="sw{" on" if on else ""}"></div>'
    def pill(t, bg, fg): return f'<span style="font-size:12px;font-weight:500;padding:3px 9px;border-radius:10px;background:{bg};color:{fg}">{t}</span>'
    dl = f"""<div class="grp"><div class="gh"><div class="t">Downloads</div></div>
<div class="sr"><div class="l"><b>Save new torrents to</b><span>Starred folders show in the left menu and in Add torrent</span></div>
<div class="num" style="padding:0 10px;gap:7px;color:var(--ink)">{ic("folder",15,"#7C7E86")}D:\\Downloads</div><div class="num" style="padding:0 12px">Change…</div></div>
<div class="sr"><div class="l"><b>Keep unfinished files in a separate folder</b><span>Kept in D:\\Downloads\\Unfinished until complete, then moved</span></div>{sw(False)}</div>
<div class="sr"><div class="l"><b>Start torrents right away</b><span>Otherwise they are added paused</span></div>{sw(True)}</div>
<div class="sr"><div class="l"><b>Pre-allocate disk space</b><span>Reserves the full size up front, for torrents added from now on</span></div>{sw(False)}</div></div>"""
    net = f"""<div class="grp"><div class="gh"><div class="t">Network</div></div>
<div class="sr"><div class="l"><b>Listening port</b><span>TCP and uTP · open once a peer connects in</span></div>{num("41256","")}{pill("Open","#E3F2E8","#166534")}</div>
<div class="sr"><div class="l"><b>Map port with UPnP</b><span>Lets other peers reach you behind a router</span></div>{sw(True)}</div>
<div class="sr"><div class="l"><b>DHT, peer exchange, local discovery</b><span>Find peers without trackers</span></div>{sw(True)}</div>
<div class="sr"><div class="l"><b>Encryption</b><span>Not supported by the torrent engine yet</span></div>{pill("Not available","var(--field)","var(--dim)")}</div></div>"""
    seed = f"""<div class="grp"><div class="gh"><div class="t">Seeding</div></div>
<div class="sr"><div class="l"><b>Stop seeding at ratio</b><span>Empty: no limit</span></div><div class="num"><span class="v" style="color:var(--faint)">–</span><span class="u">ratio</span></div></div>
<div class="sr"><div class="l"><b>Or after</b><span>Counted from when it finished</span></div><div class="num"><span class="v" style="color:var(--faint)">–</span><span class="u">days</span></div></div>
<div class="sr"><div class="l"><b>Then</b><span>Removing keeps the downloaded files</span></div><div class="segc"><div class="on">Pause</div><div>Remove torrent</div></div></div></div>"""
    app = f"""<div class="grp"><div class="gh"><div class="t">App</div></div>
<div class="sr"><div class="l"><b>Open at login</b><span>Starts in the tray</span></div>{sw(False)}</div>
<div class="sr"><div class="l"><b>Close to tray</b><span>Downloads go on with the window closed</span></div>{sw(True)}</div>
<div class="sr"><div class="l"><b>Open magnet links and .torrent files</b><span>Membrane opens them</span></div>{pill("Default","#E3F2E8","#166534")}</div>
<div class="sr"><div class="l"><b>Notify when a download finishes</b></div>{sw(True)}</div>
<div class="sr"><div class="l"><b>Theme</b></div><div class="segc"><div>Light</div><div>Dark</div><div class="on">Follow system</div></div></div>
<div class="sr"><div class="l"><b>Interface size</b><span>Auto follows the system scale. Applies after a restart.</span></div><div class="segc"><div class="on">Auto</div><div>100%</div><div>150%</div><div>200%</div><div>300%</div></div></div></div>"""
    return dl + net + seed + app

def about_body():
    def btn(t): return f'<div class="num" style="padding:0 12px">{t}</div>'
    hero = f"""<div class="grp" style="padding:26px 18px;display:flex;flex-direction:column;align-items:center;text-align:center;gap:6px">
<img src="icon.png" alt="" style="width:72px;height:72px">
<div style="font-size:20px;font-weight:600;margin-top:4px">Membrane</div>
<div style="font-size:13px;color:var(--dim)">Version 0.1.0 · a light BitTorrent client for Windows and Debian</div>
<div style="font-size:12.5px;color:var(--faint)">MIT or Apache-2.0</div></div>"""
    built = f"""<div class="grp"><div class="gh"><div class="t">Built with</div></div>
<div class="sr"><div class="l"><b>librqbit 9.1</b><span>Torrent engine · Apache-2.0</span></div></div>
<div class="sr"><div class="l"><b>Slint 1.19</b><span>User interface · Royalty-free licence</span></div>
<div style="display:flex;align-items:center;gap:7px;height:30px;padding:0 12px;border-radius:8px;background:#18181B;color:#fff;font-size:12.5px;font-weight:500">{ic("bolt",13,"#fff",2)}Made with Slint</div></div>
<div class="sr"><div class="l"><b>Funnel Sans</b><span>Font · SIL Open Font License</span></div></div>
<div class="sr"><div class="l"><b>All third-party licences</b><span>Every library and font that ships with Membrane</span></div>{btn("View licences")}</div></div>"""
    files = f"""<div class="grp"><div class="gh"><div class="t">Your files</div></div>
<div class="sr"><div class="l"><b>Settings</b><span>%APPDATA%\\Membrane\\settings.toml</span></div>{btn("Open folder")}</div>
<div class="sr"><div class="l"><b>Torrent list and data usage</b><span>%APPDATA%\\Membrane</span></div>{btn("Open folder")}</div></div>"""
    return hero + built + files

def window(W, H, page="Speed & data"):
    bar = (f'<div class="bar" style="padding-right:0"><span class="t">{page.replace("&","&amp;")}</span><div style="flex:1"></div>'
           f'<div class="srch">{ic("search",15,"#7C7E86")}Search settings</div>'
           f'<div style="display:flex;align-self:stretch;margin-left:12px">{"".join(f"<div style=\"width:46px;display:flex;align-items:center;justify-content:center;color:var(--dim)\">{ic(i,s)}</div>" for i,s in [("min",15),("max",13),("close",15)])}</div></div>')
    return (f'<div class="win" style="width:{W}px;height:{H}px">{side(page)}<div class="main">{bar}'
            f'<div class="set"><div class="col">{body() if page=="Speed & data" else general_body() if page=="General" else about_body()}</div></div></div></div>')

def page(b, w, h):
    return f'<!doctype html><html><head><meta charset="utf-8"><style>{CSS}{CSS3}</style></head><body style="width:{w}px;height:{h}px;overflow:hidden"><div style="padding:24px">{b}</div></body></html>'

with open(os.path.join(OUT, "v2-settings-speed.html"), "w") as f: f.write(page(window(1440, 900), 1488, 948))
with open(os.path.join(OUT, "v2-settings-speed-full.html"), "w") as f: f.write(page(window(1440, 1420), 1488, 1468))
with open(os.path.join(OUT, "v2-settings-speed-1280x720.html"), "w") as f: f.write(page(window(1280, 720), 1328, 768))
with open(os.path.join(OUT, "v2-settings-general.html"), "w") as f: f.write(page(window(1440, 900, "General"), 1488, 948))
with open(os.path.join(OUT, "v2-settings-general-full.html"), "w") as f: f.write(page(window(1440, 1360, "General"), 1488, 1408))
with open(os.path.join(OUT, "v2-settings-about.html"), "w") as f: f.write(page(window(1440, 900, "About"), 1488, 948))
