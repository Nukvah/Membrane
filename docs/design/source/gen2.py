#!/usr/bin/env python3
"""Quiet native, main window v2 (closer to the original Quiet native proposal), Funnel Sans."""
import os, random
from gen import I, ic, TORRENTS, OUT, flag

CSS = """
@font-face{font-family:Funnel;src:url(FunnelSans-latin.woff2) format('woff2');font-weight:300 800}
@font-face{font-family:Funnel;src:url(FunnelSans-ext.woff2) format('woff2');font-weight:300 800;unicode-range:U+0100-02BA,U+1E00-1EFF}
:root{--ink:#18181B;--dim:#5F6168;--faint:#7C7E86;--line:#E7E7EA;--line2:#F0F0F2;--side:#F4F4F5;--insp:#FCFCFD;
--acc:#2459D6;--acc-soft:#EAF0FD;--acc-soft2:#DCE6FB;--up:#C2570C;--upl:#16A34A;--green:#16A34A;--purple:#6D28D9;--field:#F1F1F3;--track:#ECECEF}
*{box-sizing:border-box}
body{margin:0;background:#E8E8EC;font-family:Funnel,sans-serif;font-weight:300;color:var(--ink);font-feature-settings:'tnum';-webkit-font-smoothing:antialiased}
b,strong{font-weight:600}
.win{position:relative;background:#fff;display:flex;overflow:hidden;border:1px solid #D4D4DA;border-radius:10px;box-shadow:0 24px 50px -24px rgba(20,20,30,.3)}
.side{width:208px;background:var(--side);border-right:1px solid var(--line);display:flex;flex-direction:column;flex:none;padding:0 10px}
.brand{height:52px;display:flex;align-items:center;gap:9px;padding:0 8px;font-weight:600;font-size:14.5px}
.brand img{width:22px;height:22px}
.ni{display:flex;align-items:center;gap:10px;height:30px;padding:0 10px;border-radius:7px;font-size:13.5px}
.ni svg{color:var(--dim)}
.ni .c{margin-left:auto;font-size:12px;color:var(--faint)}
.ni.on{background:#E4E4E7;font-weight:500}.ni.on svg{color:var(--ink)}
.sec{font-size:12px;font-weight:500;color:var(--faint);padding:16px 10px 5px}
.tot{border-top:1px solid var(--line);padding:12px 10px 4px;display:flex;flex-direction:column;gap:6px;font-size:12.5px;color:var(--dim)}
.tot div{display:flex;justify-content:space-between}
.tot b{font-weight:500}
.main{flex:1;min-width:0;display:flex;flex-direction:column}
.bar{height:52px;display:flex;align-items:center;gap:4px;padding:0 12px 0 16px;border-bottom:1px solid var(--line);flex:none}
.bar .t{font-weight:600;font-size:15px;margin-right:8px}
.ib{width:32px;height:32px;border-radius:7px;display:flex;align-items:center;justify-content:center;color:var(--dim)}
.sortb{height:32px;display:flex;align-items:center;gap:7px;padding:0 10px;border-radius:8px;font-size:13px;background:var(--field);margin-left:6px}
.sortb svg{color:var(--dim)}
.srch{height:32px;width:210px;display:flex;align-items:center;gap:8px;padding:0 10px;border-radius:8px;background:var(--field);font-size:13px;color:var(--faint)}
.add{height:32px;display:flex;align-items:center;gap:6px;padding:0 13px 0 11px;border-radius:8px;background:var(--acc);color:#fff;font-size:13px;font-weight:500;margin-left:8px}
.list{flex:1;min-height:0;overflow:hidden}
.row{display:flex;align-items:center;gap:13px;height:58px;padding:0 18px 0 16px;border-bottom:1px solid var(--line)}
.row.sel{background:var(--acc-soft)}
.ri{width:32px;height:32px;border-radius:8px;background:var(--side);display:flex;align-items:center;justify-content:center;flex:none}
.row.sel .ri{background:var(--acc-soft2)}
.rm{flex:1;min-width:0;display:flex;flex-direction:column;gap:5px}
.l1{display:flex;align-items:baseline;gap:10px}
.nm{flex:1;min-width:0;font-size:13.5px;font-weight:500;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.sz{font-size:12.5px;color:var(--dim)}
.pb{height:4px;border-radius:2px;background:var(--track)}.pb i{display:block;height:4px;border-radius:2px}
.l2{display:flex;font-size:12.5px;color:var(--dim);white-space:nowrap}
.l2 .p{font-weight:500;margin-right:8px}
.l2 .r{margin-left:auto;color:var(--faint)}
.insp{position:relative;width:400px;flex:none;border-left:1px solid var(--line);background:var(--insp);display:flex;flex-direction:column}
.wc{height:36px;display:flex;justify-content:flex-end;flex:none}
.wc div{width:46px;display:flex;align-items:center;justify-content:center;color:var(--dim)}
.ic{padding:0 20px 16px;display:flex;flex-direction:column;gap:14px;flex:1;min-height:0}
.card{border:1px solid var(--line);border-radius:10px;background:#fff}
.kv div{display:flex;justify-content:space-between;font-size:13px;height:23px;align-items:center}
.kv span:first-child{color:var(--dim)}
.kv span:last-child{font-weight:500}
.tabs{display:flex;padding:3px;background:var(--field);border-radius:8px}
.tabs div{flex:1;text-align:center;height:27px;line-height:27px;font-size:13px;color:var(--dim);border-radius:6px}
.tabs .on{background:#fff;color:var(--ink);font-weight:500;box-shadow:0 1px 2px rgba(0,0,0,.08)}
.cb{width:15px;height:15px;border-radius:4px;border:1.5px solid #B4B6BC;display:flex;align-items:center;justify-content:center;flex:none;background:#fff}
.cb.on{background:var(--acc);border-color:var(--acc)}
.flag{width:16px;height:11px;border-radius:2px;display:inline-block;box-shadow:0 0 0 .5px rgba(0,0,0,.15);flex:none}
.cap{font-size:12px;font-weight:500;color:var(--faint)}
"""

COL = {"dl": "var(--acc)", "seed": "var(--green)", "paused": "#6B6D74", "queued": "var(--purple)", "stalled": "var(--up)", "done": "var(--green)"}
ICONC = {"dl": "#2459D6", "seed": "#16A34A", "paused": "#5F6168", "queued": "#6D28D9", "stalled": "#C2570C", "done": "#16A34A"}

def row(t, sel, sort='Progress'):
    name, size, pct, st, dn, up, eta, peers, ratio = t
    c = COL[st]
    if st == "dl": txt = f"{dn} · {eta} left"
    elif st == "seed": txt = f"Seeding · ↑ {up}"
    elif st == "done": txt = "Completed"
    else: txt = {"paused": "Paused", "queued": "Waiting in queue", "stalled": "No peers available"}[st]
    conn = peers.split("/")[0]
    right = {"Peers": f"{conn} peers", "Ratio": f"ratio {ratio}"}.get(sort, "")
    return (f'<div class="row{" sel" if sel else ""}"><div class="ri">{ic("file",16,ICONC[st])}</div><div class="rm">'
            f'<div class="l1"><div class="nm">{name}</div><div class="sz">{size}</div></div>'
            f'<div class="pb"><i style="width:{max(pct,1)}%;background:{c}"></i></div>'
            f'<div class="l2"><span class="p" style="color:{c}">{pct}%</span><span>{txt}</span><span class="r">{right}</span></div></div></div>')

def side():
    items = [("list","All torrents",16,True),("down","Downloading",4,False),("up","Seeding",6,False),("pause","Paused",2,False),("done","Completed",8,False)]
    nav = "".join(f'<div class="ni{" on" if on else ""}">{ic(i,16)}<span>{t}</span><span class="c">{c}</span></div>' for i,t,c,on in items)
    fol = "".join(f'<div class="ni">{ic("folder",16)}<span>{t}</span><span class="c">{c}</span></div>' for t,c in [("Datasets",3),("OS images",2),("Audio",5),("Video",3)])
    return (f'<div class="side"><div class="brand"><img src="icon.png" alt="">Membrane</div>{nav}<div class="sec">Folders</div>{fol}<div style="flex:1"></div>'
            f'<div class="tot"><div><span>Download</span><b style="color:var(--acc)">26.3 MB/s</b></div><div><span>Upload</span><b style="color:var(--upl)">2.9 MB/s</b></div>'
            f'<div><span>Free space</span><b>212 GB</b></div><div><span>This month</span><b>412 GB <span style="color:var(--faint);font-weight:300">of 2 TB</span></b></div></div>'
            f'<div class="ni" style="margin:6px 0 10px">{ic("gear",16)}<span>Settings</span></div></div>')

def chart(W=330, H=84):
    random.seed(5); v = 7.0; dn = []; up = []
    for i in range(61):
        v = max(4, min(9.6, v + random.gauss(0, .5))); dn.append(v); up.append(.6 + random.gauss(0, .12))
    def pts(vals): return " L".join(f"{i*W/60:.1f},{H-vals[i]/10.5*H:.1f}" for i in range(61))
    return (f'<svg width="{W}" height="{H}" style="display:block"><path d="M{pts(dn)} L{W},{H} L0,{H}Z" fill="#2459D614"/>'
            f'<path d="M{pts(dn)}" fill="none" stroke="#2459D6" stroke-width="1.6"/><path d="M{pts(up)}" fill="none" stroke="#16A34A" stroke-width="1.4"/></svg>')

def pieces():
    random.seed(7); cols, rows = 36, 5; out = []
    for k in range(cols * rows):
        x = (k % cols) / cols; r = random.random()
        if r < (.92 if x < .6 else .3): s = "#9DB9F0"
        elif r < .97 and .5 < x < .85 and random.random() < .45: s = "#2459D6"
        else: s = "#ECECEF"
        out.append(f'<i style="display:block;height:8px;border-radius:2px;background:{s}"></i>')
    return f'<div style="display:grid;grid-template-columns:repeat({cols},1fr);gap:2px">' + "".join(out) + '</div>'

def inspector(tab="Overview"):
    peers = [("HU","Membrane 0.1","2.1 MB/s"),("DE","rqbit 9.1","1.8 MB/s"),("FI","Transmission 4.0","1.3 MB/s"),("NL","libtorrent 2.0","940 KB/s"),("FR","qBittorrent 5.1","610 KB/s")]
    pl = "".join(f'<div style="display:flex;align-items:center;gap:10px;height:26px;font-size:13px">{flag(c)}<span style="flex:1">{n}</span><span style="color:var(--acc);font-weight:500">{s}</span></div>' for c,n,s in peers)
    body = (f'''<div><div style="display:flex;justify-content:space-between;margin-bottom:7px"><span class="cap">Pieces</span><span style="font-size:12px;color:var(--faint)">1,078 of 1,712</span></div>{pieces()}</div>
<div><div class="cap" style="margin-bottom:3px">Fastest peers</div>{pl}</div>''' if tab == "Overview" else TABC[tab]())
    tabs = "".join(f'<div class="{"on" if tab.startswith(k) else ""}">{k}</div>' for k in ["Overview","Trackers","Peers","Files"])
    return f'''<div class="insp"><div class="wc"><div>{ic("min",15)}</div><div>{ic("max",13)}</div><div>{ic("close",15)}</div></div>
<div class="ic">
<div><div style="font-size:16px;font-weight:600;line-height:1.3">Moonforge OS 25.04 desktop amd64.iso</div>
<div style="font-size:13px;color:var(--dim);margin-top:3px">4.2 GB · added today 18:02</div></div>
<div class="card" style="padding:12px 14px 10px">
 <div style="display:flex;align-items:baseline;gap:10px"><span style="font-size:22px;font-weight:600;color:var(--acc)">8.4 MB/s</span>
 <span style="font-size:13px;color:var(--upl);font-weight:500">↑ 320 KB/s</span><span style="margin-left:auto;font-size:12px;color:var(--faint)">last 60 s</span></div>
 <div style="margin-top:8px">{chart()}</div></div>
<div class="kv">
 <div><span>Progress</span><span>63% · 3 min left</span></div>
 <div><span>Peers</span><span>42 connected of 118</span></div>
 <div><span>Ratio</span><span>0.08</span></div>
 <div><span>Save to</span><span>D:\\Downloads\\OS images</span></div></div>
<div class="tabs">{tabs}</div>
{body}
</div></div>'''

def trackers(menu=False):
    tr = [("udp://tracker.moonforge.example:6969", "Working", "#E3F2E8", "#166534", "31 seeds · 56 leeches · 87 peers", "next in 12 min"),
          ("https://torrent.moonforge.example/announce", "Working", "#E3F2E8", "#166534", "29 seeds · 51 leeches · 80 peers", "next in 28 min"),
          ("udp://open.demotracker.example:1337", "Updating", "#E8EEFB", "#1E4BB0", "asking now…", ""),
          ("udp://tracker.oldmirror.example:80", "Error", "#FBE7E4", "#9A2B22", "Connection refused", "retry in 4 min")]
    rows = "".join(f'''<div style="padding:7px 0;border-bottom:1px solid var(--line2)">
<div style="display:flex;align-items:center;gap:8px"><span style="flex:1;min-width:0;font-size:13px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis">{u}</span>
<span style="font-size:11.5px;font-weight:500;padding:1px 8px;border-radius:9px;background:{bg};color:{fg}">{st}</span></div>
<div style="display:flex;font-size:12px;color:var(--dim);margin-top:2px"><span>{a}</span><span style="margin-left:auto;color:var(--faint)">{b}</span></div></div>''' for u,st,bg,fg,a,b in tr)
    src = "".join(f'''<div style="flex:1;border:1px solid var(--line);border-radius:8px;background:#fff;padding:7px 10px"><div style="font-size:12px;color:var(--dim)">{t}</div><div style="font-size:13.5px;font-weight:500">{n} <span style="font-weight:300;color:var(--dim);font-size:12px">peers</span></div></div>''' for t,n in [("DHT","22"),("Peer exchange","9"),("Local network","0")])
    return f'''<div><div style="display:flex;align-items:center"><span class="cap">Trackers · 4</span><span style="margin-left:8px;height:24px;display:inline-flex;align-items:center;gap:5px;padding:0 8px;border-radius:6px;font-size:12px;background:{"var(--acc-soft)" if menu else "var(--field)"};color:var(--dim)">{ic("sort",13)}Status{ic("down",11,"#5F6168",2.2)}</span><span style="margin-left:auto;font-size:13px;color:var(--acc);display:flex;gap:4px;align-items:center">{ic("plus",14,"#2459D6",2)}Add tracker</span></div>
<div style="margin-top:2px">{rows}</div></div>
{tmenu() if menu else ""}<div><div class="cap" style="margin-bottom:6px">Other sources</div><div style="display:flex;gap:8px">{src}</div></div>'''

def tmenu():
    items = ["Status","Peers","Seeds","Leeches","Next announce"]
    rows = "".join(f'<div style="display:flex;align-items:center;gap:8px;height:28px;padding:0 8px;border-radius:5px;font-size:13px;{"background:var(--acc-soft)" if k=="Status" else ""}"><span style="width:14px">{ic("check",13,"#2459D6",2.4) if k=="Status" else ""}</span>{k}</div>' for k in items)
    seg = f'<div style="display:flex;padding:2px;background:var(--field);border-radius:6px;margin:2px"><div style="flex:1;display:flex;align-items:center;justify-content:center;gap:4px;height:24px;font-size:12px;color:var(--dim)">{ic("up",12,"currentColor",2.2)}Ascending</div><div style="flex:1;display:flex;align-items:center;justify-content:center;gap:4px;height:24px;font-size:12px;background:#fff;border-radius:4px;font-weight:500;box-shadow:0 1px 2px rgba(0,0,0,.08)">{ic("down",12,"currentColor",2.2)}Descending</div></div>'
    return f'<div style="position:absolute;left:88px;top:438px;width:220px;background:#fff;border:1px solid #DADADF;border-radius:9px;box-shadow:0 12px 32px -8px rgba(20,20,30,.28),0 2px 6px rgba(20,20,30,.08);padding:5px;z-index:5"><div style="font-size:11.5px;font-weight:500;color:var(--faint);padding:4px 8px">Sort trackers by</div>{rows}<div style="height:1px;background:var(--line);margin:5px 2px"></div>{seg}</div>'

TOT = [("412 MB","9.8 MB"),("366 MB","0 B"),("251 MB","4.1 MB"),("188 MB","12 MB"),("97 MB","21 MB"),("80 MB","0 B"),("31 MB","15 MB"),("12 MB","0 B")]

def peers_tab():
    chips = "".join(f'<span style="display:inline-flex;align-items:center;gap:5px;height:24px;padding:0 9px;border-radius:12px;font-size:12px;{"background:var(--acc-soft);color:var(--acc);font-weight:500" if c=="All" else "background:var(--field);color:var(--dim)"}">{flag(c) if c in ("HU","DE","NL","FR") else ""}{c} <span style="color:var(--faint);font-weight:300">{n}</span></span>'
                    for c,n in [("All","42"),("HU","9"),("DE","8"),("NL","6"),("+6 more","19")])
    ps = [("HU","Membrane 0.1","81.183.24.17","uTP",100,"2.1 MB/s","48 KB/s"),("DE","rqbit 9.1","91.64.112.8","TCP",100,"1.8 MB/s","0"),
          ("FI","Transmission 4.0","85.76.3.201","uTP",92,"1.3 MB/s","22 KB/s"),("NL","libtorrent 2.0","145.53.9.66","TCP",100,"940 KB/s","61 KB/s"),
          ("FR","qBittorrent 5.1","90.12.140.4","uTP",71,"610 KB/s","104 KB/s"),("PL","Deluge 2.2","83.24.77.150","TCP",100,"420 KB/s","0"),
          ("HU","Membrane 0.1","188.6.211.39","uTP",38,"180 KB/s","85 KB/s"),("DE","rqbit 9.1","79.199.4.12","TCP",100,"96 KB/s","0")]
    rows = "".join(f'''<div style="display:flex;align-items:center;gap:10px;height:36px;border-bottom:1px solid var(--line2)">{flag(c)}
<div style="flex:1;min-width:0"><div style="font-size:13px;line-height:1.2">{cl}</div><div style="font-size:11.5px;color:var(--faint)">{ip} · {tp}</div></div>
<div style="width:62px"><div class="pb" style="height:3px"><i style="height:3px;width:{h}%;background:{"var(--green)" if h==100 else "#7FA6EC"}"></i></div><div style="font-size:11.5px;color:var(--dim);margin-top:2px">{"Seed" if h==100 else f"{h}%"}</div></div>
<div style="width:66px;text-align:right"><div style="font-size:13px;color:var(--acc);font-weight:500;line-height:1.2">{d}</div><div style="font-size:11.5px;color:var(--faint)">{dt}</div></div><div style="width:60px;text-align:right"><div style="font-size:13px;line-height:1.2;color:{"var(--faint)" if u=="0" else "var(--up)"}">{"–" if u=="0" else u}</div><div style="font-size:11.5px;color:var(--faint)">{ut}</div></div></div>''' for (c,cl,ip,tp,h,d,u),(dt,ut) in zip(ps,TOT))
    return f'''<div style="display:flex;flex-direction:column;gap:8px"><div style="display:flex;align-items:center"><span class="cap">Peers · 42 of 118</span><span style="margin-left:8px;height:24px;display:inline-flex;align-items:center;gap:5px;padding:0 8px;border-radius:6px;font-size:12px;background:var(--field);color:var(--dim)">{ic("sort",13)}Down{ic("down",11,"#5F6168",2.2)}</span>
<span style="margin-left:auto;font-size:12px;color:var(--faint)"><span style="color:var(--acc)">↓</span> down &nbsp;<span style="color:var(--upl)">↑</span> up</span></div>
<div style="display:flex;flex-wrap:wrap;gap:5px">{chips}</div><div>{rows}</div></div>'''

def ficon(kind):
    # Stand-ins for the system's file-type icons.
    if kind == "folder": return '<svg width="16" height="16" viewBox="0 0 24 24" style="flex:none"><path d="M2.5 6.5a2 2 0 0 1 2-2h4.5l2 2h8.5a2 2 0 0 1 2 2V18a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2z" fill="#F2C14E"/><path d="M2.5 9h19v9a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2z" fill="#F7D277"/></svg>'
    col = {"iso":"#6B7280","txt":"#3B82F6","sig":"#8B5CF6","zip":"#D97706","pdf":"#DC2626","sum":"#3B82F6"}[kind]
    mark = {"iso":'<circle cx="12" cy="14" r="3.6" fill="none" stroke="#fff" stroke-width="1.6"/><circle cx="12" cy="14" r="1" fill="#fff"/>',
            "txt":'<path d="M8 12h8M8 15h8M8 18h5" stroke="#fff" stroke-width="1.4"/>',"sum":'<path d="M8 12h8M8 15h8M8 18h5" stroke="#fff" stroke-width="1.4"/>',
            "sig":'<path d="M8 17c2-3 3 1 5-2s2 1 3 0" stroke="#fff" stroke-width="1.4" fill="none"/>',
            "zip":'<path d="M12 9v1.5M12 12v1.5M12 15v1.5" stroke="#fff" stroke-width="1.6"/>',
            "pdf":'<text x="12" y="17.5" font-size="6.5" font-family="Arial" font-weight="700" fill="#fff" text-anchor="middle">PDF</text>'}[kind]
    return f'<svg width="16" height="16" viewBox="0 0 24 24" style="flex:none"><path d="M5 3h9.5L19 7.5V21H5z" fill="{col}"/><path d="M14.5 3v4.5H19" fill="#ffffff66"/>{mark}</svg>'

def files_tab():
    fs = [(0,"folder","moonforge-25.04",None,"4.20 GB",63,"",True),(1,"iso","moonforge-25.04-desktop-amd64.iso",True,"4.18 GB",63,"Normal",False),
          (1,"sum","SHA256SUMS",True,"1 KB",100,"High",False),(1,"sig","SHA256SUMS.sig",True,"1 KB",100,"Normal",False),
          (1,"folder","extras",None,"18.6 MB",40,"",True),(2,"txt","release-notes.txt",True,"18 KB",100,"Normal",False),
          (2,"zip","wallpapers.zip",False,"18.4 MB",0,"Skip",False),(2,"pdf","installer-guide.pdf",True,"212 KB",100,"Normal",False)]
    def box(c):
        if c is True: return f'<span class="cb on">{ic("check",11,"#fff",3)}</span>'
        if c is None: return f'<span class="cb on">{ic("min",11,"#fff",3)}</span>'
        return '<span class="cb"></span>'
    rows = ""
    for d,k,n,c,sz,p,pr,op in fs:
        chev = ic("chev-d",12,"#7C7E86",2) if k=="folder" else '<span style="width:12px;flex:none"></span>'
        prc = {"High":"var(--up)","Skip":"var(--faint)","Normal":"var(--dim)"}.get(pr,"")
        prs = f'<span style="width:58px;display:flex;justify-content:flex-end;align-items:center;gap:2px;font-size:12px;color:{prc}">{pr}{ic("chev-d",10,"#9A9CA3",2)}</span>' if pr else '<span style="width:58px"></span>'
        pc = "var(--green)" if p==100 else "var(--acc)"
        rows += f'''<div style="display:flex;align-items:center;gap:7px;height:38px;border-bottom:1px solid var(--line2);padding-left:{d*16}px;{"color:var(--faint)" if c is False else ""}">{chev}{box(c)}{ficon(k)}
<span style="flex:1;min-width:0"><span style="display:block;font-size:13px;line-height:1.25;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;{"font-weight:500" if k=="folder" else ""}">{n}</span>
<span style="display:block;font-size:11.5px;color:var(--faint)">{sz} · {p}%</span></span>
<span class="pb" style="display:block;width:44px;height:3px;flex:none"><i style="height:3px;width:{max(p,1)}%;background:{pc}"></i></span>{prs}</div>'''
    return f'''<div style="display:flex;flex-direction:column;gap:8px">
<div style="display:flex;align-items:center"><span class="cap">Files · 7 of 8 · 4.20 GB</span><span style="margin-left:8px;height:24px;display:inline-flex;align-items:center;gap:5px;padding:0 8px;border-radius:6px;font-size:12px;background:var(--field);color:var(--dim)">{ic("sort",13)}Name{ic("up",11,"#5F6168",2.2)}</span></div>
<div class="srch" style="width:auto;height:30px">{ic("search",14,"#7C7E86")}Search files</div>
<div>{rows}</div></div>'''

TABC = {"Trackers": trackers, "TrackersMenu": lambda: trackers(True), "Peers": peers_tab, "Files": files_tab}

def window(W, H, n=None, tab="Overview", sort="Progress", order=None):
    rows = "".join(row(t, t[0].startswith("Moonforge"), sort) for i, t in enumerate(order or (TORRENTS[:n] if n else TORRENTS)))
    bar = (f'<div class="bar"><span class="t">All torrents</span><div class="ib">{ic("play",16)}</div><div class="ib">{ic("pause",16)}</div><div class="ib">{ic("trash",16)}</div>'
           f'<div class="sortb">{ic("sort",15)}{sort}{ic("down",12,"#5F6168",2.2)}</div><div style="flex:1"></div>'
           f'<div class="srch">{ic("search",15,"#7C7E86")}Search</div><div class="add">{ic("plus",15,"#fff",2.2)}Add</div></div>')
    return f'<div class="win" style="width:{W}px;height:{H}px">{side()}<div class="main">{bar}<div class="list">{rows}</div></div>{inspector(tab)}</div>'

def page(body, w, h):
    return f'<!doctype html><html><head><meta charset="utf-8"><style>{CSS}</style></head><body style="width:{w}px;height:{h}px;overflow:hidden"><div style="padding:24px">{body}</div></body></html>'

with open(os.path.join(OUT, "v2-main-overview.html"), "w") as f: f.write(page(window(1440, 900), 1488, 948))
with open(os.path.join(OUT, "v2-main-1280x720.html"), "w") as f: f.write(page(window(1280, 720), 1328, 768))

SRC = f''' <div><div class="lb">Magnet link or .torrent file</div>
  <div style="display:flex;gap:8px"><div class="fld" style="flex:1">{ic("link",15,"#7C7E86")}<span style="flex:1;white-space:nowrap;overflow:hidden;text-overflow:ellipsis">magnet:?xt=urn:btih:7c41e09b5d2f8a63c1e0…&amp;dn=Mirelle-Open-Dataset-v4</span>{ic("check",15,"#16A34A",2.2)}</div>
  <div class="btn">Browse…</div></div></div>
'''

def add_dialog(source=True):
    fs = [(0,"folder","Mirelle-Open-Dataset-v4",None,"31.0 GB",True),(1,"file","images-train.tar",True,"24.2 GB",False),(1,"file","images-val.tar",True,"5.9 GB",False),
          (1,"file","labels.parquet",True,"820 MB",False),(1,"folder","previews",False,"64 MB",False),(1,"file","README.md",True,"12 KB",False),(1,"file","LICENSE.txt",True,"4 KB",False)]
    def box(c):
        if c is True: return f'<span class="cb on">{ic("check",11,"#fff",3)}</span>'
        if c is None: return f'<span class="cb on">{ic("min",11,"#fff",3)}</span>'
        return '<span class="cb"></span>'
    tree = "".join(f'''<div class="fr" style="padding-left:{12+d*20}px;{"color:var(--faint)" if c is False else ""}">{(ic("chev-d",12,"#7C7E86",2) if d==0 else ic("chev-r",12,"#7C7E86",2)) if k=="folder" else '<span style="width:12px"></span>'}{box(c)}{ic(k,15,"#7C7E86")}
<span style="flex:1;{"font-weight:500" if d==0 else ""}">{n}{"/" if k=="folder" else ""}</span><span style="color:var(--dim)">{s}</span></div>''' for d,k,n,c,s,_ in fs)
    stars = "".join(f'<span class="chip{" on" if f=="Datasets" else ""}">{ic("star",12,"#C2570C",2)}{f}</span>' for f in ["Datasets","OS images","Audio","Video"])
    src = SRC if source else ''
    return f'''<div style="position:absolute;inset:0;background:rgba(24,24,27,.32)"></div>
<div class="dlg">
<div style="display:flex;align-items:flex-start;padding:18px 20px 0">
 <div><div style="font-size:17px;font-weight:600">Add torrent</div><div style="font-size:13px;color:var(--dim);margin-top:3px">Mirelle-Open-Dataset-v4 · 31.0 GB · 6 files</div></div>
 <div style="margin-left:auto;color:var(--dim);margin-top:2px">{ic("close",16)}</div></div>
<div style="padding:16px 20px;display:flex;flex-direction:column;gap:14px">
{src} <div><div class="lb">Save to</div>
  <div style="display:flex;gap:8px"><div class="fld" style="flex:1">{ic("folder",15,"#7C7E86")}<span style="flex:1">D:\\Downloads\\Datasets</span>{ic("star",14,"#C2570C",2)}</div><div class="btn">Change…</div></div>
  <div style="display:flex;gap:6px;margin-top:8px;align-items:center">{stars}</div>
  <div style="margin-top:10px"><div style="display:flex;height:6px;border-radius:3px;overflow:hidden;background:var(--track)"><i style="width:58%;background:#C9CBD1"></i><i style="width:13%;background:var(--acc)"></i></div>
  <div style="display:flex;justify-content:space-between;font-size:12px;color:var(--dim);margin-top:5px"><span><b style="color:var(--acc);font-weight:500">30.9 GB</b> selected</span><span><b style="font-weight:500;color:var(--ink)">212 GB</b> free of 465 GB</span></div></div></div>
 <div><div style="display:flex;align-items:center;margin-bottom:7px"><span class="lb" style="margin:0">Files</span><span style="font-size:12px;color:var(--faint);margin-left:8px">5 of 6 selected</span>
  <div class="srch" style="margin-left:auto;width:180px;height:28px">{ic("search",14,"#7C7E86")}Search files</div></div>
  <div style="border:1px solid var(--line);border-radius:9px;overflow:hidden">{tree}</div></div>
 <div style="display:flex;flex-direction:column;gap:8px;font-size:13px">
  <div style="display:flex;gap:9px;align-items:center">{box(True)}Start downloading right away</div>
  <div style="display:flex;gap:9px;align-items:center;color:var(--faint)">{box(False)}Download pieces in order <span style="font-size:12px">· coming later</span></div></div>
</div>
<div style="display:flex;justify-content:flex-end;gap:8px;padding:12px 20px;border-top:1px solid var(--line);background:var(--insp)">
 <div class="btn" style="background:#fff">Cancel</div><div class="btn" style="background:var(--acc);color:#fff;border-color:var(--acc);font-weight:500">Add torrent</div></div>
</div>'''

CSS2 = """
.dlg{position:absolute;left:50%;top:50%;transform:translate(-50%,-50%);width:600px;background:#fff;border-radius:12px;border:1px solid #D4D4DA;box-shadow:0 30px 70px -16px rgba(20,20,30,.42);overflow:hidden}
.lb{font-size:13px;font-weight:500;margin-bottom:6px}
.fld{height:34px;border:1px solid #D4D4DA;border-radius:8px;display:flex;align-items:center;gap:8px;padding:0 10px;font-size:13px;min-width:0}
.btn{height:34px;border:1px solid #D4D4DA;border-radius:8px;padding:0 14px;display:flex;align-items:center;font-size:13px;flex:none}
.chip{display:inline-flex;align-items:center;gap:5px;height:26px;padding:0 10px;border-radius:13px;background:var(--field);font-size:12.5px;color:var(--dim)}
.chip.on{background:var(--acc-soft);color:var(--acc);font-weight:500}
.fr{display:flex;align-items:center;gap:8px;height:32px;padding-right:12px;border-bottom:1px solid var(--line2);font-size:13px}
.fr:last-child{border-bottom:0}
.cb{width:15px;height:15px;border-radius:4px;border:1.5px solid #B4B6BC;display:flex;align-items:center;justify-content:center;flex:none;background:#fff}
.cb.on{background:var(--acc);border-color:var(--acc)}
"""
def page2(body, w, h):
    return f'<!doctype html><html><head><meta charset="utf-8"><style>{CSS}{CSS2}</style></head><body style="width:{w}px;height:{h}px;overflow:hidden"><div style="padding:24px">{body}</div></body></html>'

_w = window(1440, 900)
with open(os.path.join(OUT, "v2-add-torrent.html"), "w") as f: f.write(page2(_w[:-6] + add_dialog() + "</div>", 1488, 948))
_w = window(1280, 720)
with open(os.path.join(OUT, "v2-add-torrent-1280x720.html"), "w") as f: f.write(page2(_w[:-6] + add_dialog() + "</div>", 1328, 768))
_w = window(1440, 900)
with open(os.path.join(OUT, "v2-add-torrent-handoff.html"), "w") as f: f.write(page2(_w[:-6] + add_dialog(False) + "</div>", 1488, 948))

with open(os.path.join(OUT, "v2-trackers.html"), "w") as f: f.write(page(window(1440, 900, tab="Trackers"), 1488, 948))
with open(os.path.join(OUT, "v2-trackers-1280x720.html"), "w") as f: f.write(page(window(1280, 720, tab="Trackers"), 1328, 768))
with open(os.path.join(OUT, "v2-trackers-sort.html"), "w") as f: f.write(page(window(1440, 900, tab="TrackersMenu"), 1488, 948))
with open(os.path.join(OUT, "v2-peers.html"), "w") as f: f.write(page(window(1440, 900, tab="Peers"), 1488, 948))
with open(os.path.join(OUT, "v2-peers-1280x720.html"), "w") as f: f.write(page(window(1280, 720, tab="Peers"), 1328, 768))
with open(os.path.join(OUT, "v2-files.html"), "w") as f: f.write(page(window(1440, 900, tab="Files"), 1488, 948))
with open(os.path.join(OUT, "v2-files-1280x720.html"), "w") as f: f.write(page(window(1280, 720, tab="Files"), 1328, 768))
_byratio = sorted(TORRENTS, key=lambda t: -float(t[8]))
with open(os.path.join(OUT, "v2-main-sort-ratio.html"), "w") as f: f.write(page(window(1440, 900, sort="Ratio", order=_byratio), 1488, 948))
