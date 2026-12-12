#!/usr/bin/env python3
"""Quiet native: update check + updater mockups (light, Funnel Sans 300)."""
import os, re
import gen
from gen import ic, OUT
import gen2
from gen2 import CSS, CSS2
import gen3
from gen3 import CSS3

gen.I["refresh"] = "M19.5 12a7.5 7.5 0 1 1-2.2-5.3M19.5 4.5v4h-4"
gen.I["sparkle"] = "M12 3.5l1.9 5.1 5.1 1.9-5.1 1.9L12 17.5l-1.9-5.1L5 10.5l5.1-1.9zM18.5 16l.8 2 2 .8-2 .8-.8 2-.8-2-2-.8 2-.8z"
gen.I["shield"] = "M12 3.5l7 2.8v5.2c0 4.4-3 7.8-7 9-4-1.2-7-4.6-7-9V6.3z"
gen.I["lock"] = "M6.5 11h11v9h-11zM9 11V8a3 3 0 0 1 6 0v3"
gen.I["ext"] = "M14 4.5h5.5V10M19.5 4.5l-8 8M17 14v5.5H4.5V7H10"

CSS5 = """
.upd{margin:2px 0 8px;border:1px solid #CFDBF6;background:#fff;border-radius:10px;padding:10px 11px 11px;display:flex;flex-direction:column;gap:7px;box-shadow:0 1px 2px rgba(36,89,214,.06)}
.upd .h{display:flex;align-items:center;gap:8px;font-size:13px;font-weight:500}
.upd .h .dot{width:7px;height:7px;border-radius:4px;background:var(--acc);flex:none}
.upd .s{font-size:12px;color:var(--dim);line-height:1.4}
.upd .b{height:28px;border-radius:7px;background:var(--acc);color:#fff;font-size:12.5px;font-weight:500;display:flex;align-items:center;justify-content:center;gap:6px}
.upd.ok{border-color:#CDE8D6}.upd.ok .h .dot{background:var(--green)}
.upd .x{margin-left:auto;color:var(--faint)}
.notes{display:flex;flex-direction:column;gap:7px;font-size:13px;line-height:1.45}
.notes div{display:flex;gap:9px}.notes div:before{content:"";width:5px;height:5px;border-radius:3px;background:#B4B6BC;margin-top:7px;flex:none}
.meta{display:flex;gap:16px;font-size:12px;color:var(--dim)}
.meta span{display:flex;align-items:center;gap:5px}
.hint{display:flex;gap:10px;align-items:flex-start;background:var(--field);border-radius:9px;padding:10px 12px;font-size:12.5px;color:var(--dim);line-height:1.45}
.hint svg{flex:none;margin-top:1px}
.pbar{height:5px;border-radius:3px;background:var(--track);overflow:hidden}.pbar i{display:block;height:5px;background:var(--acc);border-radius:3px}
.steps{display:flex;flex-direction:column;gap:9px;font-size:13px}
.steps div{display:flex;align-items:center;gap:10px}
.steps .d{color:var(--faint)}
.spin{width:16px;height:16px;border-radius:8px;border:2px solid var(--acc-soft2);border-top-color:var(--acc);flex:none}
.pill{font-size:12px;font-weight:500;padding:3px 9px;border-radius:10px;white-space:nowrap}
"""

def card_ready(os_="win"):
    s = "Downloaded and checked. Takes a few seconds, your torrents carry on." if os_ == "win" else "Takes a few seconds, your torrents carry on."
    b = "Restart to update" if os_ == "win" else "Update now"
    return (f'<div class="upd"><div class="h"><span class="dot"></span>Membrane 0.2.0 is ready<span class="x">{ic("close",13)}</span></div>'
            f'<div class="s">{s}</div><div class="b">{ic("refresh",14,"#fff",2)}{b}</div>'
            f'<div style="font-size:12px;color:var(--acc);font-weight:500;text-align:center">What\'s new</div></div>')

def card_done():
    return (f'<div class="upd ok"><div class="h"><span class="dot"></span>Updated to 0.2.0<span class="x">{ic("close",13)}</span></div>'
            f'<div class="s">All 16 torrents picked up where they left off. <span style="color:var(--acc);font-weight:500">What\'s new</span></div></div>')

def main(W, H, card="", dlg=""):
    w = gen2.window(W, H)
    if card:
        w = w.replace('<div class="tot">', card + '<div class="tot">', 1)
    if dlg:
        w = w[:-6] + dlg + "</div>"
    return w

NOTES = ["Torrents with tens of thousands of files import without freezing the window",
         "Pieces you are missing from rare peers are asked for first, so downloads finish sooner",
         "Right-click a torrent to copy its magnet link",
         "Fixes: the tray icon now shows the right speed after waking from sleep"]

def dialog(os_="win"):
    notes = "".join(f"<div>{n}</div>" for n in NOTES)
    if os_ == "win":
        meta = (f'<span>{ic("down",13,"#7C7E86",2)}8.4 MB, already downloaded</span>'
                f'<span>{ic("shield",13,"#15803D",2)}Signature checked</span>')
        how = (f'<div class="hint">{ic("refresh",15,"#7C7E86")}<div>Membrane closes, installs the update and opens again by itself, '
               f'usually in under 10 seconds. Downloads pause for that moment and resume. No admin rights or clicks needed.</div></div>')
        later = "Later: install when I quit"
        go = "Restart and update"
    else:
        meta = (f'<span>{ic("down",13,"#7C7E86",2)}8.1 MB</span>'
                f'<span>{ic("shield",13,"#15803D",2)}From Membrane\'s signed package source</span>')
        how = (f'<div class="hint">{ic("lock",15,"#7C7E86")}<div>Debian asks for your password once, then installs the package the normal way. '
               f'Membrane reopens by itself and your torrents carry on. The same update also shows in Software updates if you prefer that.</div></div>')
        later = "Later"
        go = "Update now"
    return f'''<div style="position:absolute;inset:0;background:rgba(24,24,27,.32)"></div>
<div class="dlg" style="width:520px">
<div style="display:flex;align-items:flex-start;gap:14px;padding:20px 20px 0">
 <img src="icon.png" alt="" style="width:44px;height:44px">
 <div><div style="font-size:17px;font-weight:600">Membrane 0.2.0 is ready</div><div style="font-size:13px;color:var(--dim);margin-top:3px">You have 0.1.0 · released 10 December</div></div>
 <div style="margin-left:auto;color:var(--dim);margin-top:2px">{ic("close",16)}</div></div>
<div style="padding:16px 20px 18px;display:flex;flex-direction:column;gap:14px">
 <div><div class="lb" style="margin-bottom:8px">What's new</div><div class="notes">{notes}</div>
 <div style="font-size:12.5px;color:var(--acc);font-weight:500;margin-top:9px;display:flex;align-items:center;gap:5px">Full release notes on GitHub{ic("ext",12,"#2459D6",2)}</div></div>
 <div class="meta">{meta}</div>
 {how}
</div>
<div style="display:flex;justify-content:flex-end;gap:8px;padding:12px 20px;border-top:1px solid var(--line);background:var(--insp)">
 <div class="btn" style="background:#fff;margin-right:auto;color:var(--dim)">Skip this version</div>
 <div class="btn" style="background:#fff">{later}</div><div class="btn" style="background:var(--acc);color:#fff;border-color:var(--acc);font-weight:500">{ic("refresh",14,"#fff",2)}&nbsp;{go}</div></div>
</div>'''

def updating():
    return f'''<div style="position:absolute;inset:0;background:rgba(24,24,27,.32)"></div>
<div class="dlg" style="width:420px">
<div style="padding:24px 24px 22px;display:flex;flex-direction:column;gap:16px">
 <div style="display:flex;align-items:center;gap:12px"><div class="spin"></div><div style="font-size:16px;font-weight:600">Updating to 0.2.0</div></div>
 <div class="steps">
  <div>{ic("check",15,"#15803D",2.4)}Saved your torrents and their progress</div>
  <div><div class="spin" style="width:11px;height:11px;margin:0 2px"></div>Closing Membrane to install</div>
  <div class="d"><span style="width:15px"></span>Opening again</div></div>
 <div class="pbar"><i style="width:42%"></i></div>
 <div style="font-size:12.5px;color:var(--faint)">The window disappears for a few seconds. You don't need to do anything.</div>
</div></div>'''

def sw(on): return f'<div class="sw{" on" if on else ""}"></div>'
def btn(t, extra=""): return f'<div class="num" style="padding:0 12px;gap:6px;{extra}">{t}</div>'

def updates_group(os_="win", state="ok"):
    if state == "ok":
        st = (f'<div class="sr"><div class="l"><b style="display:flex;align-items:center;gap:8px">{ic("check",15,"#15803D",2.4)}Membrane is up to date</b>'
              f'<span>Version 0.1.0 · checked today at 14:02</span></div>{btn(ic("refresh",14,"#5F6168",2)+"Check now")}</div>')
    else:
        st = (f'<div class="sr" style="background:#FBFCFF"><div class="l"><b style="display:flex;align-items:center;gap:8px"><span style="width:8px;height:8px;border-radius:4px;background:var(--acc)"></span>Membrane 0.2.0 is ready</b>'
              f'<span>You have 0.1.0 · {"downloaded and checked" if os_=="win" else "from the Membrane package source"} · <span style="color:var(--acc);font-weight:500">What\'s new</span></span></div>'
              f'<div class="num" style="padding:0 12px;gap:6px;background:var(--acc);border-color:var(--acc);color:#fff;font-weight:500">{ic("refresh",14,"#fff",2)}{"Restart to update" if os_=="win" else "Update now"}</div></div>')
    chk = (f'<div class="sr"><div class="l"><b>Check for updates</b><span>Once a day Membrane asks GitHub which version is newest. '
           f'Nothing about you or your torrents is sent.</span></div>{sw(True)}</div>')
    if os_ == "win":
        how = (f'<div class="sr"><div class="l"><b>When an update is ready</b><span>Downloads are about 8 MB, checked against Membrane\'s signature before use</span></div>'
               f'<div class="segc"><div class="on">Download, then ask</div><div>Install when I quit</div><div>Only tell me</div></div></div>')
        src = (f'<div class="sr"><div class="l"><b>Release notes and older versions</b><span>github.com/Nukvah/membrane/releases</span></div>{btn("Open"+ic("ext",12,"#5F6168",2))}</div>')
    else:
        how = (f'<div class="sr"><div class="l"><b>Package source</b><span>Added when you installed the .deb, so updates also arrive with your system\'s Software updates and apt upgrade. '
               f'Signed with Membrane\'s key.</span></div><span class="pill" style="background:#E3F2E8;color:#166534">On</span></div>'
               f'<div class="sr"><div class="l"><b>Use Membrane\'s package source</b><span>Turn off to update by downloading the .deb yourself</span></div>{sw(True)}</div>')
        src = (f'<div class="sr"><div class="l"><b>Release notes and older versions</b><span>github.com/Nukvah/membrane/releases</span></div>{btn("Open"+ic("ext",12,"#5F6168",2))}</div>')
    return f'<div class="grp"><div class="gh"><div class="t">Updates</div></div>{st}{chk}{how}{src}</div>'

def about(os_="win", state="ok"):
    b = gen3.about_body()
    hero_end = b.index('<div class="grp"><div class="gh"><div class="t">Built with')
    b = b[:hero_end] + updates_group(os_, state) + b[hero_end:]
    if os_ != "win":
        b = b.replace("%APPDATA%\\Membrane\\settings.toml", "~/.config/membrane/settings.toml").replace("%APPDATA%\\Membrane", "~/.local/share/membrane")
    return b

def settings_window(W, H, body):
    w = gen3.window(W, H, "About")
    a = gen3.about_body()
    return w.replace(a, body)

def page(b, w, h):
    return f'<!doctype html><html><head><meta charset="utf-8"><style>{CSS}{CSS2}{CSS3}{CSS5}</style></head><body style="width:{w}px;height:{h}px;overflow:hidden"><div style="padding:24px">{b}</div></body></html>'

shots = {
    "u1-ready-sidebar": (main(1440, 900, card_ready()), 1488, 948),
    "u2-whats-new": (main(1440, 900, card_ready(), dialog()), 1488, 948),
    "u3-updating": (main(1440, 900, "", updating()), 1488, 948),
    "u4-updated": (main(1440, 900, card_done()), 1488, 948),
    "u5-settings-windows": (settings_window(1440, 1160, about("win")), 1488, 1208),
    "u6-settings-ready": (settings_window(1440, 900, about("win", "ready")), 1488, 948),
    "u7-debian-whats-new": (main(1440, 900, card_ready("deb"), dialog("deb")), 1488, 948),
    "u8-debian-settings": (settings_window(1440, 1200, about("deb")), 1488, 1248),
    "u9-ready-1280x720": (main(1280, 720, card_ready()), 1328, 768),
}
os.makedirs(OUT, exist_ok=True)
for n, (b, w, h) in shots.items():
    with open(os.path.join(OUT, n + ".html"), "w") as f:
        f.write(page(b, w, h))
print("ok")
