# Packaging

Membrane ships as a Windows installer and a Debian package. Both are built by
[`build.sh`](build.sh) into `target/package/`, and by the **Packages** workflow on GitHub
(Actions › Packages › Run workflow), which keeps them as downloadable artifacts. Pushing a
version tag (`v0.1.0`) also drafts a GitHub release with both files; nothing is published
until the draft is.

| | Windows | Debian |
|---|---|---|
| File | `Membrane-0.1.0-setup-x64.exe` | `membrane_0.1.0-1_amd64.deb` |
| Tool | NSIS 3 (`makensis`, runs on Linux too) | `cargo-deb` |
| Licence list | `cargo-about` 0.9.3 | `cargo-about` 0.9.3 |

```sh
cargo install cargo-about --version 0.9.3 --features cli --locked
cargo install cargo-deb --locked
packaging/build.sh deb                                # builds the program too
packaging/build.sh windows target/release/membrane.exe  # from a program built on Windows
```

## Windows installer

Per user, no administrator rights:

- The program goes in `%LOCALAPPDATA%\Programs\Membrane` (the folder can be changed).
- **Start menu shortcut** (ticked) and **Desktop shortcut** (not ticked).
- Membrane is always listed in "Open with" and in Settings › Apps › Default apps.
  **Open magnet links and .torrent files with Membrane** (ticked) also makes it the app for both,
  unless the user already picked another app in Windows, which only the user can change; the
  app's Settings › General then offers to open Default apps.
  These are the same `HKCU` keys the app's **Use Membrane** button writes (`src/handlers.rs`).
- Installed apps lists Membrane with its icon, version and size.
- A running Membrane is asked to quit first (`membrane --quit`, which waits until it has saved
  and exited), so installing over a running copy works.

The uninstaller removes the program, the shortcuts, the uninstall entry, the "Open at login"
entry and the magnet/.torrent keys that still point at this Membrane (another client's setup
is left alone). Its one choice, **Settings and torrent list** (not ticked), also removes
`%APPDATA%\Membrane`. Downloaded files are never removed. A silent uninstall
(`uninstall.exe /S`) keeps the settings.

## Debian package

Installs `/usr/bin/membrane`, the menu entry `io.github.nukvah.membrane.desktop` (named after the AppStream id, so GNOME
Software can match the app to its package; it declares
`x-scheme-handler/magnet` and `application/x-bittorrent`), the icon in `hicolor` from 16 to
256 px, AppStream metadata (so software centres show it) plus the same as a one-app catalog in
`/usr/share/swcatalog/xml/membrane.xml` (GNOME Software's App Details only searches catalogs), a man page, and the licences in
`/usr/share/doc/membrane`. Debian's triggers refresh the menu, MIME and icon caches.

Both MIME types are already known to `shared-mime-info`, so the package adds none. With the
.deb installed, the app's **Use Membrane** button only sets the defaults in
`~/.config/mimeapps.list` and leaves the system menu entry in charge.

The package is built on Debian 12 in CI, so it installs on Debian 12 and later. Built on a
newer system (like the cloud test box, Ubuntu 24.04), it asks for that system's glibc.

Other Linux formats (AppImage, Flatpak) are not built. Flatpak would need its own sandbox
permissions for the download folders and the tray; AppImage would be the easier one to add.

## Windows code signing

The installer and `membrane.exe` are not signed, so Windows SmartScreen shows
"Windows protected your PC" on the first downloads, until the file builds up reputation.
Users get past it with **More info › Run anyway**. Options, none taken yet:

| Option | Cost | Fits Membrane? |
|---|---|---|
| Stay unsigned | Free | Works; the warning stays for new releases until they gain reputation. |
| [SignPath Foundation](https://signpath.org/terms) | Free for open source | Needs every component under an OSI licence. Slint is used under its royalty-free licence, which is not OSI, so this would mean using Slint under GPL-3.0 instead. Also needs MFA for the team, a code-signing policy page and a manual approval per release. |
| [Azure Artifact Signing](https://azure.microsoft.com/en-us/pricing/details/artifact-signing/) (was Trusted Signing) | Monthly fee | Individual developers can only sign up from the USA or Canada; organisations from the EU too. Not open to a private developer in the EU today. |
| OV certificate from a CA | Yearly fee, hardware token or cloud HSM | Signs, but since 2024 neither OV nor EV skips SmartScreen's reputation check, so the warning still shows at first. |

winget (the Windows package manager) accepts unsigned installers, so listing Membrane there
does not depend on any of these.
