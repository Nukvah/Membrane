# Bundled fonts

The fonts are compiled into the binary (`import` in `app.slint`); nothing is unpacked at start.

- **FunnelSans-\*.ttf**: the UI font, weights 300 (Light, the default) to 800 (ExtraBold), one
  file per weight as served by Google Fonts, with the typographic family name ("Funnel Sans")
  added to each name table. Its default digits are tabular, so live numbers (speeds, sizes,
  times) keep their width as they change. SIL Open Font License 1.1 (`OFL-FunnelSans.txt`).
- **RobotoMono-Regular.ttf**: fixed-width text that is not just digits (the info hash).
  Subset to Latin-1, typographic family name added. SIL Open Font License 1.1
  (`OFL-RobotoMono.txt`).
