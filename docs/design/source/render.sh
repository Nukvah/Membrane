#!/bin/sh
# Renders the mockups: python3 gen*.py writes HTML into out/, headless Chrome takes 2x screenshots.
# Funnel Sans woff2 files are expected next to these scripts (Google Fonts, OFL).
# gen_dark.py writes out/dark-*.html and loads the app's own Funnel Sans TTFs; copy the tray-black-64 and tray-white-64 icons to out/icon.png and out/icon-dark.png.
set -e
cd "$(dirname "$0")"
python3 gen.py && python3 gen2.py && python3 gen3.py && python3 gen4.py && python3 gen5.py && python3 gen_dark.py
cd out
for f in ${1:-*}.html; do
  n=${f%.html}
  case $n in *1280x720*) s="1280,720";; *) s="1488,948";; esac
  google-chrome --headless=new --no-sandbox --disable-gpu --hide-scrollbars --force-device-scale-factor=2 --window-size=$s --screenshot="$PWD/$n.png" "file://$PWD/$f" 2>/dev/null
done
