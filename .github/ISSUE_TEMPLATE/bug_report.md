---
name: Bug report
about: Something in Membrane doesn't work as it should
labels: bug
---

**What happened**


**What you expected**


**Steps to reproduce**
1.
2.

**Membrane version and system**
Version (Settings › About), Windows or Debian, and the screen scale if it looks wrong.

**If Membrane is slow to start**
Quit Membrane (tray › Quit), start it from a terminal so it prints its log, then paste the lines that begin with `start:`
and `restored` (how long each part of the start took):

- Windows (PowerShell): `& "$env:LOCALAPPDATA\Programs\Membrane\membrane.exe"`
- Debian: `membrane`

How many torrents are in the list, and the largest one's file count, help too.
