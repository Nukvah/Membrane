#!/bin/sh
# Renders the mockups: python3 gen*.py writes HTML into out/, headless Chrome takes 2x screenshots.
# Funnel Sans woff2 files are expected next to these scripts (Google Fonts, OFL).
set -e
cd "$(dirname "$0")"
python3 gen.py && python3 gen2.py && python3 gen3.py
cd out
for f in ${1:-*}.html; do
  n=${f%.html}
  case $n in *1280x720*) s="1280,720";; *) s="1488,948";; esac
  google-chrome --headless=new --no-sandbox --disable-gpu --hide-scrollbars --force-device-scale-factor=2 --window-size=$s --screenshot="$PWD/$n.png" "file://$PWD/$f" 2>/dev/null
done
