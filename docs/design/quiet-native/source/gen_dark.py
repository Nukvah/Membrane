#!/usr/bin/env python3
"""Quiet native, dark. Recolours the light v2 mockups (run gen2.py and gen3.py first) into out/dark-*.html.

Every light colour has one dark partner in DARK below; these pairs are the dark tokens the app uses.
Flags keep their own colours. White stays white where it is text or an icon on a coloured fill.
"""
import os, re

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")

# Surfaces that are white in light: the window, then raised things (cards, dialogs, menus, the "on" tab).
WINDOW = "#111113"
RAISED = "#1A1A1D"

# Ordered: context rules first, then plain colour swaps.
RULES = [
    (r"(\.win\{position:relative;)background:#fff", r"\1background:" + WINDOW),
    (r"height:16px;border-radius:8px;background:#fff", "height:16px;border-radius:8px;background:#F2F2F4"),  # toggle and slider knobs
    (r"background:#18181B;color:#fff", "background:#2E2E33;color:#F2F2F4"),  # tooltip
    (r"background:#fff\b", "background:" + RAISED),
    (r"rgba\(24,24,27,\.(28|32)\)", "rgba(0,0,0,.55)"),  # dialog scrim
    (r"rgba\(20,20,30,\.(\d+)\)", "rgba(0,0,0,.6)"),  # shadows, a lot deeper on dark
]

DARK = {
    # text
    "#18181B": "#ECECEF", "#3B3D44": "#E8E2C6",
    "#5F6168": "#A3A3AC", "#76787F": "#8C8C95", "#7C7E86": "#8C8C95", "#8C8E96": "#7D7D86", "#9A9CA3": "#7D7D86",
    "#6B6D74": "#8C8C95", "#8A8C93": "#8C8C95",
    # surfaces and lines
    "#DEDEE3": "#050506", "#E8E8EC": "#050506",
    "#F4F4F5": "#0B0B0C", "#FCFCFD": "#141416", "#F1F1F3": "#1E1E21", "#EDEDF0": "#1E1E21",
    "#E7E7EA": "#232326", "#EFEFF1": "#1B1B1E", "#F0F0F2": "#1B1B1E", "#ECECEF": "#26262A", "#E9E9EC": "#26262A",
    "#E4E4E7": "#1F1F23", "#D4D4DA": "#2E2E33", "#D4D4D8": "#2E2E33", "#CFCFD5": "#2E2E33", "#DADADF": "#2E2E33",
    "#DADBE0": "#2E2E33", "#B4B6BC": "#505058", "#C9CBD1": "#3A3A40",
    # accent and states
    "#2459D6": "#5B8CF0", "#2459D614": "#5B8CF024", "#EAF0FD": "#16203A", "#DCE6FB": "#1E2C4C",
    "#B9C8F0": "#34508A", "#9DB9F0": "#34508A", "#7FA6EC": "#3F6CC4",
    "#C2570C": "#F08A4B", "#16A34A": "#4CC27E", "#E59A63": "#C9733A", "#15803D": "#4CC27E", "#6D28D9": "#A78BFA", "#0E7490": "#38A9C9",
    "#C42B1C": "#C42B1C",
    # pills
    "#E3F2E8": "#173A26", "#166534": "#7FDCA6", "#E8EEFB": "#16203A", "#1E4BB0": "#93B4FF",
    "#FBE7E4": "#41201C", "#9A2B22": "#F59A8F",
    # sticky notes on the mockups
    "#FFF7D6": "#3A3216", "#EEDC94": "#5C4E1C",
}

FONTS = "".join(
    f"@font-face{{font-family:Funnel;src:url(../../../../../crates/membrane-app/ui/fonts/FunnelSans-{n}.ttf);font-weight:{w}}}"
    for n, w in [("Light", 300), ("Regular", 400), ("Medium", 500), ("SemiBold", 600), ("Bold", 700), ("ExtraBold", 800)])

def recolour(html):
    flags = []
    def keep(m):
        flags.append(m.group(0)); return f"\0{len(flags)-1}\0"
    html = re.sub(r'class="flag" style="[^"]*"', keep, html)
    for a, b in RULES:
        html = re.sub(a, b, html)
    pat = re.compile("|".join(sorted((re.escape(k) for k in DARK), key=len, reverse=True)) + r"(?![0-9A-Fa-f])", re.I)
    html = pat.sub(lambda m: DARK[next(k for k in DARK if k.lower() == m.group(0).lower())], html)
    html = re.sub(r"\0(\d+)\0", lambda m: flags[int(m.group(1))], html)
    html = html.replace('src="icon.png"', 'src="icon-dark.png"')
    html = re.sub(r"@font-face\{font-family:Funnel;[^}]*\}", "", html).replace("<style>", "<style>" + FONTS, 1)
    return html.replace("<style>", "<style>:root{color-scheme:dark}", 1)

for f in sorted(os.listdir(OUT)):
    if f.startswith("v2-") and f.endswith(".html"):
        with open(os.path.join(OUT, f)) as src:
            html = recolour(src.read())
        with open(os.path.join(OUT, "dark-" + f[3:]), "w") as dst:
            dst.write(html)
