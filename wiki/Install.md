Download the newest package from the [releases page](https://github.com/Nukvah/membrane/releases/latest).

- **Windows 10 and 11:** run `Membrane-X.Y.Z-setup-x64.exe`. It installs for your user only,
  without administrator rights, and can make Membrane open magnet links and `.torrent` files.
  The installer is not signed yet, so SmartScreen may warn: **More info › Run anyway**.
  Uninstall from Settings › Apps; your downloads are kept, and your settings too unless you tick
  the box to remove them. Membrane offers new versions itself and installs them in one click.
- **Debian 12 or later:** `sudo apt install ./membrane_X.Y.Z-1_amd64.deb`. Membrane appears in
  the app menu and is offered for magnet links and `.torrent` files.
  The package adds Membrane's apt source, so updates come with the rest of the system.
  Remove with `sudo apt remove membrane` (settings in your home folder are kept).

How the packages are built: [packaging/README.md](../packaging/README.md).
