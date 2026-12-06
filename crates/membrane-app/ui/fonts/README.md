# Bundled fonts

Both fonts are compiled into the binary (`import` in `app.slint`); nothing is unpacked at start.

- **Figtree.ttf**: the UI font, variable weight 300–900. SIL Open Font License 1.1 (`OFL.txt`).
- **AtkinsonHyperlegibleMono.ttf**: live numbers only (speeds, sizes, times, percentages,
  peer counts, the current speed next to the limits in Settings), so they keep the same width as they change. Variable
  weight 200–800, Latin subset as served by Google Fonts (about 34 KB), with the typographic
  family name and licence entries added to its name table. SIL Open Font License 1.1
  (`OFL-AtkinsonHyperlegibleMono.txt`).

Slint 1.19 cannot switch on OpenType features such as Figtree's tabular figures (`tnum`),
which is why the numbers use a monospaced font instead.
