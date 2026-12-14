# Membrane

A light BitTorrent client for Windows and Linux, written in Rust. Desktop first: Windows and
Debian are the targets; Android may follow, macOS is not planned.

## Using Membrane

- [Install](Install.md): the Windows installer and the Debian package.
- [Features](Features.md): everything the app does today.

## Working on Membrane

- [Handoff](Handoff.md): start here. Where the project stands, the rules, how changes are
  judged and released, and what is next.
- [Build and run](Build-and-run.md): building from source, command-line options and where
  settings and downloads live.
- [Development](Development.md): environment variables, local test swarms, interop tests and
  the memory budget.
- [Roadmap](Roadmap.md): what is being worked on and what comes later.
- [Engine race](Engine-race.md): the benchmark against other engines and its results.
- [Shalidor's Insights](Shalidors-Insights.md): the current engine milestone, step by step.
- Design: the Quiet native rules and mockups are kept next to the code, in
  [docs/design](../docs/design/README.md).

These pages are published from the `wiki/` folder of the repository on every merge to `main`.
Edits made on the wiki website are overwritten; change the files in `wiki/` instead.
