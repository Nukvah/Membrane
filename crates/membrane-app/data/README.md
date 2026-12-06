# Bundled data

The data files are read in place from the binary (`src/geo.rs`); nothing is unpacked at start.

## ip-country.bin

IP address to country, for the flags in the Peers tab. Built from the
[ip-location-db](https://github.com/sapics/ip-location-db) **user-country** tables
(`user-country-ipv4-num.csv` and `user-country-ipv6.csv`, December 2026), which are
published under the [Public Domain Dedication and License v1.0](https://opendatacommons.org/licenses/pddl/1-0/)
(free to use, no attribution needed). IPv6 is kept at /32 granularity. About 2 MB.

Rebuild: `python3 -I tools/geo/make_ip_country.py user-country-ipv4-num.csv user-country-ipv6.csv crates/membrane-app/data/ip-country.bin`

## flags.bin

257 country flags as 42×28 PNGs (21×14 at 2x) with rounded corners and a thin outline, drawn
from [flag-icons](https://github.com/lipis/flag-icons) 7.6.0 (MIT, see `flag-icons-LICENSE.txt`).
Images, not emoji, because Windows does not draw emoji flags. About 380 KB.

Rebuild: `python3 -I tools/geo/make_flags.py FLAG_ICONS/flags/4x3 crates/membrane-app/data/flags.bin`
(needs `resvg` and Pillow).

## icon/

The app icon, pre-scaled from the two 1024 px masters in `tools/icon/`:
`app-N.png` (the M on its dark square: window, About bar, Linux menu entry),
`tray-N.png` (the glass M alone, for the tray) and `membrane.ico` (the .exe icon on Windows,
built in by `build.rs`). About 190 KB, of which about 90 KB goes into the binary.

Rebuild: `python3 -I tools/icon/make_icons.py` (needs Pillow).
