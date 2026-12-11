#!/usr/bin/env python3
"""Quiet native: Settings › Import (from qBittorrent / Transmission). Light, Funnel Sans 300."""
import os
import gen
from gen import ic, OUT
from gen2 import CSS
from gen3 import CSS3, num

gen.I["import"] = "M12 4v10.5M7.5 10l4.5 4.5 4.5-4.5M4.5 15v3a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2v-3"
gen.I["magnet"] = "M6 4.5v7a6 6 0 0 0 12 0v-7h-4v7a2 2 0 0 1-4 0v-7zM6 8.5h4M14 8.5h4"
gen.I["info"] = "M12 3.5a8.5 8.5 0 1 0 0 17a8.5 8.5 0 1 0 0-17M12 11v5M12 8h.01"
gen.I["tag"] = "M4 4.5h7l8.5 8.5-6.5 6.5L4.5 11zM8.5 8.5h.01"

CSS4 = """
.col{width:860px}
.intro{font-size:13.5px;color:var(--dim);line-height:1.5;margin-bottom:-6px}
.src{display:grid;grid-template-columns:1fr 1fr;gap:12px}
.sc{position:relative;border:1px solid var(--line);border-radius:12px;background:#fff;padding:14px 16px;display:flex;gap:13px;align-items:flex-start}
.sc.on{border-color:var(--acc);box-shadow:0 0 0 1px var(--acc);background:#FBFCFF}
.mono{width:40px;height:40px;border-radius:10px;background:var(--side);border:1px solid var(--line);display:flex;align-items:center;justify-content:center;font-weight:600;font-size:14px;color:var(--dim);flex:none}
.sc .t{font-size:14.5px;font-weight:600}
.sc .s{font-size:12.5px;color:var(--dim);margin-top:2px}
.sc .p{font-size:12px;color:var(--faint);margin-top:6px;display:flex;align-items:center;gap:6px}
.rad{position:absolute;right:14px;top:14px;width:18px;height:18px;border-radius:9px;border:1.5px solid #B4B6BC;background:#fff}
.sc.on .rad{border:5px solid var(--acc)}
.other{display:flex;align-items:center;gap:8px;font-size:12.5px;color:var(--dim);margin-top:-10px;padding-left:2px}
.other a{color:var(--acc);font-weight:500;text-decoration:none}
.warn{display:flex;align-items:center;gap:12px;border:1px solid #F5D6B8;background:#FFF8F1;border-radius:10px;padding:11px 14px;font-size:13px;color:#7C3A0A}
.warn b{font-weight:600}
.btn{height:30px;display:flex;align-items:center;gap:6px;padding:0 12px;border-radius:8px;border:1px solid #D4D4DA;background:#fff;font-size:12.5px;font-weight:500;color:var(--ink);flex:none;white-space:nowrap}
.btn.pri{background:var(--acc);border-color:var(--acc);color:#fff}
.chips{display:flex;gap:6px;padding:0 18px 12px;align-items:center}
.chip{height:28px;display:flex;align-items:center;gap:6px;padding:0 11px;border-radius:14px;background:var(--field);font-size:12.5px;color:var(--dim)}
.chip b{font-weight:500;color:var(--ink)}
.chip.on{background:var(--ink);color:#fff}.chip.on b{color:#fff}
.ssm{margin-left:auto;height:28px;width:190px;display:flex;align-items:center;gap:7px;padding:0 10px;border-radius:8px;background:var(--field);font-size:12.5px;color:var(--faint)}
.lh{display:flex;align-items:center;gap:12px;height:34px;padding:0 18px;border-top:1px solid var(--line);font-size:12px;color:var(--faint);background:#FCFCFD}
.pr{display:flex;align-items:center;gap:12px;height:52px;padding:0 18px;border-top:1px solid var(--line2)}
.pr.off .nm,.pr.off .l2b,.pr.off .ri{opacity:.5}
.pr .ri{width:30px;height:30px;border-radius:8px;background:var(--side);display:flex;align-items:center;justify-content:center;flex:none;color:var(--dim)}
.pr .m{flex:1;min-width:0;display:flex;flex-direction:column;gap:3px}
.pr .l1b{display:flex;gap:10px;align-items:baseline}
.pr .nm{flex:1;min-width:0;font-size:13.5px;font-weight:500;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.pr .l2b{display:flex;align-items:center;gap:6px;font-size:12px;color:var(--dim);white-space:nowrap;overflow:hidden}
.pr .l2b svg{color:var(--faint)}
.lab{font-size:11.5px;font-weight:500;padding:1px 7px;border-radius:9px;background:#EEF0F4;color:#4B5060}
.st{width:170px;flex:none;display:flex;flex-direction:column;gap:5px}
.st .a{display:flex;align-items:center;gap:6px;font-size:12.5px;font-weight:500}
.st .a i{width:7px;height:7px;border-radius:4px;display:block;flex:none}
.st .a span:last-child{margin-left:auto;color:var(--dim);font-weight:400}
.st .bar2{height:3px;border-radius:2px;background:var(--track)}.st .bar2 i{display:block;height:3px;border-radius:2px}
.st .why{font-size:12px;color:var(--dim);font-weight:400}
.more{height:38px;display:flex;align-items:center;justify-content:center;font-size:12.5px;color:var(--acc);font-weight:500;border-top:1px solid var(--line2)}
.foot{height:62px;flex:none;border-top:1px solid var(--line);background:#fff;display:flex;align-items:center;justify-content:center}
.foot .in{width:860px;display:flex;align-items:center;gap:12px}
.foot .sum{flex:1;font-size:13px;color:var(--dim)}
.foot .sum b{color:var(--ink);font-weight:600}
.wh{display:grid;grid-template-columns:150px 1fr;gap:6px 16px;padding:4px 18px 16px;font-size:12.5px}
.wh .k{color:var(--dim)}
.wh .v{color:var(--ink);font-weight:400}
.wh .v span{color:var(--faint)}
.wh .hd{grid-column:1/-1;font-size:12px;font-weight:600;color:var(--faint);padding-top:10px;letter-spacing:.02em}
.loc{display:flex;align-items:center;gap:12px;padding:10px 18px;border-top:1px solid var(--line2)}
.loc .l{flex:1;min-width:0}
.loc b{display:block;font-size:13.5px;font-weight:500}
.loc span{display:block;font-size:12px;color:var(--dim);margin-top:1px}
.cmd{font-family:'Roboto Mono',ui-monospace,monospace;font-size:12px;background:#fff;border:1px solid #F5D6B8;border-radius:6px;padding:3px 8px;color:var(--ink)}
.tiles{display:grid;grid-template-columns:repeat(4,1fr);gap:0;border-top:1px solid var(--line2)}
.tiles div{padding:14px 18px;border-left:1px solid var(--line2)}
.tiles div:first-child{border-left:0}
.tiles b{display:block;font-size:22px;font-weight:600}
.tiles span{font-size:12.5px;color:var(--dim)}
"""

def cb(on=True, mixed=False):
    if mixed:
        return '<div class="cb on"><svg width="9" height="9" viewBox="0 0 24 24" stroke="#fff" stroke-width="4" stroke-linecap="round"><path d="M6 12h12"/></svg></div>'
    return f'<div class="cb{" on" if on else ""}">{ic("check",11,"#fff",3.2) if on else ""}</div>'

def sw(on): return f'<div class="sw{" on" if on else ""}"></div>'

def side(page="Import"):
    items = [("bolt", "Speed & data"), ("gear", "General"), ("import", "Import"), ("list", "About")]
    nav = "".join(f'<div class="sn{" on" if t == page else ""}">{ic(i,16)}<span>{t}</span></div>' for i, t in items)
    return (f'<div class="side"><div class="brand"><img src="icon.png" alt="">Membrane</div>'
            f'<div class="sn" style="color:var(--dim);margin-bottom:6px">{ic("chev-l",14)}<span>Back to torrents</span></div>'
            f'<div class="sec" style="padding-top:6px">Settings</div>{nav}<div style="flex:1"></div>'
            f'<div style="font-size:12px;color:var(--faint);padding:12px 10px 14px;line-height:1.45;border-top:1px solid var(--line)">Changes apply right away.</div></div>')

COLS = {"Seeding": "var(--green)", "Downloading": "var(--acc)", "Paused": "#6B6D74", "Queued": "var(--purple)",
        "Completed": "var(--green)", "Stopped": "#6B6D74"}

def prow(kind, name, size, path, labels, state, pct, on=True, why=None, extra=None, whycol=None):
    icon = ic({"file": "file", "dir": "folder", "magnet": "magnet"}[kind], 16)
    labs = "".join(f'<span class="lab">{l}</span>' for l in labels)
    ex = f'<span style="color:var(--faint)">·</span><span>{extra}</span>' if extra else ""
    l2 = f'{ic("folder",13)}<span style="overflow:hidden;text-overflow:ellipsis">{path}</span>{labs}{ex}'
    if why:
        c = whycol or "var(--faint)"
        st = f'<div class="st"><div class="a"><i style="background:{c}"></i><span style="color:{c}">{state}</span><span></span></div><div class="why">{why}</div></div>'
    else:
        c = COLS[state]
        st = (f'<div class="st"><div class="a"><i style="background:{c}"></i><span>{state}</span><span>{pct}%</span></div>'
              f'<div class="bar2"><i style="width:{max(pct,0)}%;background:{c}"></i></div></div>')
    return (f'<div class="pr{"" if on else " off"}">{cb(on)}<div class="ri">{icon}</div><div class="m">'
            f'<div class="l1b"><span class="nm">{name}</span><span class="sz" style="font-size:12.5px;color:var(--dim)">{size}</span></div>'
            f'<div class="l2b">{l2}</div></div>{st}</div>')

QB_ROWS = [
    ("file", "Moonforge OS 25.04 desktop amd64.iso", "4.2 GB", "D:\\Downloads\\Linux", ["Linux"], "Seeding", 100),
    ("dir", "Mirelle Open Dataset v3", "22.6 GB", "E:\\Datasets", ["Data"], "Downloading", 64, True, None, "2 renamed files"),
    ("dir", "Starfall Field Recordings (FLAC)", "1.8 GB", "D:\\Music\\Field", ["Audio", "flac"], "Paused", 100),
    ("dir", "Cobalt Ridge 3D scans", "14.4 GB", "E:\\Scans", [], "Downloading", 52, True, None, "12 files skipped"),
    ("dir", "Lumen Archive 2019–2024", "9.3 GB", "D:\\Archive", ["Archive"], "Already in Membrane", 0, False, "Same torrent, skipped"),
    ("file", "Harbor Night timelapse 8K.mkv", "3.1 GB", "D:\\Video", [], "Files missing", 0, False, "Would download again", None, "var(--up)"),
    ("magnet", "Saltmarsh birdsong archive", "size unknown", "D:\\Downloads", ["Audio"], "No metadata yet", 0, True, "Added as a magnet link"),
    ("dir", "Glasshouse photo set 2025", "6.3 GB", "D:\\Photos\\Shared", [], "Queued", 0),
    ("dir", "Quillmere public-domain audiobooks", "5.9 GB", "D:\\Audiobooks", ["Audio"], "Completed", 100),
]

def preview(rows, total, chips, src="qBittorrent", nshow=None):
    ch = "".join(f'<div class="chip{" on" if i == 0 else ""}">{t} <b>{n}</b></div>' for i, (t, n) in enumerate(chips))
    rs = rows if nshow is None else rows[:nshow]
    body = "".join(prow(*r) for r in rs)
    rest = total - len(rs)
    return (f'<div class="grp"><div class="gh"><div><div class="t">Torrents found</div>'
            f'<div class="d">Read from {src}. Each one keeps its save folder, file names and progress.</div></div></div>'
            f'<div class="chips">{ch}<div class="ssm">{ic("search",14,"#7C7E86")}Filter by name or folder</div></div>'
            f'<div class="lh">{cb(True, mixed=True)}<span style="flex:1;padding-left:42px">Name · save folder</span><span style="width:170px">State in {src}</span></div>'
            f'{body}<div class="more">Show all {total}</div></div>')

def sources(sel="qb", os_="win"):
    if os_ == "win":
        qp, tp = "%LOCALAPPDATA%\\qBittorrent\\BT_backup", "%LOCALAPPDATA%\\transmission"
        qs, ts = "214 torrents · version 5.1.2", "38 torrents"
    else:
        qp, tp = "~/.local/share/qBittorrent/BT_backup", "2 places: app and daemon service"
        qs, ts = "214 torrents · version 5.1.2", "38 torrents · version 4.0.6"
    def card(key, mono, name, sub, path):
        return (f'<div class="sc{" on" if sel == key else ""}"><div class="mono">{mono}</div><div style="min-width:0">'
                f'<div class="t">{name}</div><div class="s">{sub}</div><div class="p">{ic("folder",13)}{path}</div></div><div class="rad"></div></div>')
    return (f'<div class="src">{card("qb","qB","qBittorrent",qs,qp)}{card("tr","Tr","Transmission",ts,tp)}</div>'
            f'<div class="other">{ic("info",14,"#7C7E86")}<span>Portable install, a backup or another drive?</span><a>Choose a folder…</a></div>')

def options(src="qBittorrent", cats="categories and tags"):
    def r(t, h, ctl): return f'<div class="sr"><div class="l"><b>{t}</b><span>{h}</span></div>{ctl}</div>'
    trust = '<div class="segc"><div class="on">Trust it</div><div>Recheck every file</div></div>'
    return (f'<div class="grp"><div class="gh"><div><div class="t">How to bring them over</div>'
            f'<div class="d">Files stay where they are. Nothing is moved, copied or downloaded again.</div></div></div>'
            + r("Saved progress", f"Trust starts at once from {src}'s record of finished pieces. A torrent whose file sizes don't match is rechecked anyway. Recheck reads all 1.84 TB first, about 3 h on these disks.", trust)
            + r("Keep paused torrents paused", f"Otherwise everything starts, like after a fresh add", sw(True))
            + r(f"Keep {cats}", "Saved with each torrent, used by list filters", sw(True))
            + r("Star the folders they use", "D:\\Downloads\\Linux, E:\\Datasets and 4 more show in the left menu", sw(False))
            + r("Keep per-torrent limits", "Speed limits, ratio and seeding time goals", sw(True))
            + r("Skip torrents Membrane already has", "Matched by info hash · 6 found", sw(True))
            + r("Include torrents whose files are missing", "They download again into their old folder", sw(False))
            + '</div>')

def where(open_=True):
    if not open_:
        return (f'<div class="grp"><div class="gh">{ic("info",16,"#7C7E86")}<div class="t" style="font-size:13.5px">Where Membrane looks</div>'
                f'<div style="margin-left:auto;color:var(--dim)">{ic("chev-d",14)}</div></div></div>')
    return (f'<div class="grp"><div class="gh">{ic("info",16,"#7C7E86")}<div class="t" style="font-size:13.5px">Where Membrane looks</div>'
            f'<div style="margin-left:auto;color:var(--dim);transform:rotate(180deg)">{ic("chev-d",14)}</div></div>'
            '<div class="wh">'
            '<div class="hd">QBITTORRENT · one .fastresume and one .torrent per torrent</div>'
            '<div class="k">Windows</div><div class="v">%LOCALAPPDATA%\\qBittorrent\\BT_backup <span>· settings in %APPDATA%\\qBittorrent</span></div>'
            '<div class="k">Windows, portable</div><div class="v">profile\\qBittorrent\\data\\BT_backup <span>· next to qbittorrent.exe, choose the folder</span></div>'
            '<div class="k">Debian</div><div class="v">~/.local/share/qBittorrent/BT_backup <span>· older versions: ~/.local/share/data/qBittorrent</span></div>'
            '<div class="k">Database mode</div><div class="v">torrents.db in the same folder <span>· when qBittorrent keeps resume data in SQLite</span></div>'
            '<div class="hd">TRANSMISSION · a resume/ folder and a torrents/ folder</div>'
            '<div class="k">Windows</div><div class="v">%LOCALAPPDATA%\\transmission <span>· daemon: %LOCALAPPDATA%\\transmission-daemon</span></div>'
            '<div class="k">Debian, app</div><div class="v">~/.config/transmission <span>· GTK and Qt versions share it</span></div>'
            '<div class="k">Debian, daemon</div><div class="v">~/.config/transmission-daemon <span>· run as yourself</span></div>'
            '<div class="k">Debian, service</div><div class="v">/var/lib/transmission-daemon/.config/transmission-daemon <span>· the packaged service</span></div>'
            '</div><div style="padding:0 18px 14px;font-size:12px;color:var(--faint)">Membrane only reads these folders. The other app is never changed; remove torrents there yourself once you are happy.</div></div>')

def window(W, H, page_body, foot):
    bar = (f'<div class="bar" style="padding-right:0"><span class="t">Import</span><div style="flex:1"></div>'
           f'<div class="srch">{ic("search",15,"#7C7E86")}Search settings</div>'
           f'<div style="display:flex;align-self:stretch;margin-left:12px">{"".join(f"<div style=\"width:46px;display:flex;align-items:center;justify-content:center;color:var(--dim)\">{ic(i,s)}</div>" for i,s in [("min",15),("max",13),("close",15)])}</div></div>')
    f = f'<div class="foot"><div class="in">{foot}</div></div>' if foot else ""
    return (f'<div class="win" style="width:{W}px;height:{H}px">{side()}<div class="main">{bar}'
            f'<div class="set" style="min-height:0"><div class="col">{page_body}</div></div>{f}</div></div>')

INTRO = '<div class="intro">Bring your torrents over from another app. Membrane picks up the same files in the same folders, so finished data is reused, not downloaded again.</div>'

QB_WARN = (f'<div class="warn">{ic("alert",17,"#C2570C")}<div style="flex:1"><b>qBittorrent is still open.</b> Close it before you import, '
           f'so the two apps don\'t write to the same files at once.</div><div class="btn">Check again</div></div>')

QB_CHIPS = [("All", 214), ("Ready", 205), ("Already in Membrane", 6), ("Need a look", 3)]

def foot_qb(dis=False):
    return (f'<div class="sum"><b>205 of 214</b> selected · 1.84 TB · nothing to download again{"<br><span style=\'color:var(--up);font-size:12.5px\'>Close qBittorrent to import</span>" if dis else ""}</div>'
            f'<div class="btn" style="height:34px;padding:0 14px">Cancel</div>'
            f'<div class="btn pri" style="height:34px;padding:0 16px;{"opacity:.45" if dis else ""}">{ic("import",15,"#fff")}Import 205 torrents</div>')

def qb_body(n=6, full=False):
    return INTRO + sources("qb") + ("" if full else QB_WARN) + preview(QB_ROWS, 214, QB_CHIPS, nshow=n) + options() + where(full)

# ---------- Transmission on Debian ----------
TR_ROWS = [
    ("file", "Moonforge OS 25.04 desktop amd64.iso", "4.2 GB", "/srv/media/iso", ["linux"], "Seeding", 100),
    ("dir", "Driftwood Sessions Vol. 3 (FLAC)", "2.7 GB", "/home/rowan/Music", ["music"], "Stopped", 100),
    ("dir", "Tidewater talks, season 2", "1.2 GB", "/srv/media/talks", [], "Downloading", 77, True, None, "incomplete in /srv/media/.part"),
    ("dir", "Northwind mirror, weekly", "780 MB", "/srv/mirror", ["mirror", "weekly"], "Seeding", 100),
    ("dir", "Kestrel Engine sample assets", "640 MB", "/home/rowan/Downloads", [], "Stopped", 41),
]

def tr_body():
    loc = lambda on, t, h, c: f'<div class="loc">{cb(on)}<div class="l"><b>{t}</b><span>{h}</span></div><span style="font-size:12.5px;color:var(--dim);margin:0">{c}</span></div>'
    places = ('<div class="grp"><div class="gh"><div><div class="t">Found in 2 places</div><div class="d">Pick which Transmission to bring over</div></div></div>'
              + loc(True, "Transmission app", "~/.config/transmission", "24 torrents")
              + loc(True, "transmission-daemon service", "/var/lib/transmission-daemon/.config/transmission-daemon", "14 torrents")
              + '</div>')
    warn = (f'<div class="warn">{ic("alert",17,"#C2570C")}<div style="flex:1"><b>transmission-daemon is running.</b> Stop it first: '
            f'<span class="cmd">sudo systemctl stop transmission-daemon</span></div><div class="btn">{ic("copy",13)}Copy</div><div class="btn">Check again</div></div>')
    chips = [("All", 38), ("Ready", 37), ("Already in Membrane", 1), ("Need a look", 0)]
    return (INTRO + sources("tr", "deb") + places + warn
            + preview(TR_ROWS, 38, chips, src="Transmission")
            + options("Transmission", "labels").replace("D:\\Downloads\\Linux, E:\\Datasets and 4 more", "/srv/media/iso, /srv/mirror and 5 more").replace("6 found", "1 found").replace("1.84 TB first, about 3 h", "96 GB first, about 10 min"))

def foot_tr():
    return (f'<div class="sum"><b>37 of 38</b> selected · 96 GB · nothing to download again</div>'
            f'<div class="btn" style="height:34px;padding:0 14px">Cancel</div>'
            f'<div class="btn pri" style="height:34px;padding:0 16px">{ic("import",15,"#fff")}Import 37 torrents</div>')

# ---------- Done ----------
def done_body():
    res = (f'<div class="grp"><div class="gh">'
           f'<div style="width:36px;height:36px;border-radius:18px;background:#E3F2E8;display:flex;align-items:center;justify-content:center">{ic("check",18,"#15803D",2.4)}</div>'
           f'<div><div class="t">205 torrents imported from qBittorrent</div><div class="d">They are in your list now, in the same folders as before. Took 14 s.</div></div>'
           f'<div class="btn pri" style="margin-left:auto;height:34px;padding:0 14px">Go to torrents</div></div>'
           '<div class="tiles"><div><b>198</b><span>Started from saved progress</span></div><div><b>4</b><span>Rechecking, sizes changed</span></div>'
           '<div><b>3</b><span>Kept paused</span></div><div><b>9</b><span>Skipped</span></div></div></div>')
    def r(kind, name, size, path, state, why, col):
        return prow(kind, name, size, path, [], state, 0, True, why, None, col).replace(cb(True), "")
    chk = (f'<div class="grp"><div class="gh"><div><div class="t">Rechecking</div><div class="d">Their file sizes didn\'t match qBittorrent\'s record. They start once checked.</div></div></div>'
           + prow("dir", "Mirelle Open Dataset v3", "22.6 GB", "E:\\Datasets", [], "Downloading", 38).replace(cb(True), "").replace("Downloading", "Checking")
           + prow("dir", "Cobalt Ridge 3D scans", "14.4 GB", "E:\\Scans", [], "Queued", 0).replace(cb(True), "").replace("Queued", "Waiting to check")
           + '</div>')
    sk = ('<div class="grp"><div class="gh"><div><div class="t">Skipped</div><div class="d">Not imported. You can import them later from here.</div></div>'
          '<div class="btn" style="margin-left:auto">Import these too…</div></div>'
          + r("dir", "Lumen Archive 2019–2024", "9.3 GB", "D:\\Archive", "Already in Membrane", "Same torrent", "var(--faint)")
          + r("file", "Harbor Night timelapse 8K.mkv", "3.1 GB", "D:\\Video", "Files missing", "Would download again", "var(--up)")
          + '<div class="more">Show all 9</div></div>')
    note = '<div style="font-size:12.5px;color:var(--faint);text-align:center">qBittorrent was not changed. Remove the torrents there once you are happy, so they are not seeded twice.</div>'
    return INTRO + sources("qb") + res + chk + sk + note

def page(b, w, h):
    return f'<!doctype html><html><head><meta charset="utf-8"><style>{CSS}{CSS3}{CSS4}</style></head><body style="width:{w}px;height:{h}px;overflow:hidden"><div style="padding:24px">{b}</div></body></html>'

shots = {
    "import-qbit": (window(1440, 900, qb_body(6), foot_qb(True)), 1488, 948),
    "import-qbit-full": (window(1440, 1830, qb_body(9, True), foot_qb()), 1488, 1878),
    "import-transmission-debian": (window(1440, 1640, tr_body(), foot_tr()), 1488, 1688),
    "import-done": (window(1440, 1140, done_body(), None), 1488, 1188),
    "import-qbit-1280x720": (window(1280, 720, qb_body(6), foot_qb(True)), 1328, 768),
}
os.makedirs(OUT, exist_ok=True)
for n, (b, w, h) in shots.items():
    with open(os.path.join(OUT, n + ".html"), "w") as f:
        f.write(page(b, w, h))
print("ok")
