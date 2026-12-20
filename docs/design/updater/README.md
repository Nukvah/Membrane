# Updater

Approved 2026-12-12, redesigned for 0.2.0 on 2026-12-17 (`source/updater/prototype.html`). Goal:
updating is one click and needs no thinking. Built in `crates/membrane-app/src/update.rs`
(network, signature, install) and `update_view.rs` (state); the window draws it in
`ui/src/main/UpdateCard.svelte` (the card above the sidebar totals) and
`ui/src/main/menus/UpdateDialogs.svelte` (What's new and Updating). The mockups below are of 0.1.
Release side: `packaging/update/README.md`.

![What's new](mockups/u2-whats-new.webp)

| Mockup | What |
|---|---|
| `u1-ready-sidebar` | A new version is ready: card at the foot of the sidebar |
| `u2-whats-new` | What's new dialog (Windows) |
| `u3-updating` | The few seconds before Membrane closes to install |
| `u4-updated` | Once, after the update: "Updated to …" |
| `u5-settings-windows`, `u6-settings-ready` | Settings › About › Updates |
| `u7-debian-whats-new`, `u8-debian-settings` | Debian: apt through Membrane's package source |
| `u9-ready-1280x720` | The card at the smallest window |

`app/` has screenshots of the built version (a local test release, see below).

## How it works

- **Check**: 20 s after start, then whenever a day has passed (looked at hourly), Membrane fetches
  `latest.json` and `latest.json.sig` from `github.com/Nukvah/membrane/releases/latest/download/`.
  The manifest is Ed25519-signed; the public key is in `update.rs`. Nothing about the user is
  sent (User-Agent `Membrane/x.y.z`). Settings › About › Updates › Check for updates turns it off;
  Check now checks at once (and shows a skipped version again).
- **Windows** (installed copies only): the installer is downloaded to `<state>/updates`, its size
  and SHA-256 checked against the manifest. Restart to update shows the updating panel, quits
  (the engine saves everything), then runs `setup.exe /S /RELAUNCH`. The NSIS installer waits
  until `membrane.exe` can be written, installs, and starts `membrane --after-update`, which
  waits for the old instance's lock instead of handing over to it. Per-user install: no UAC.
  Files our app downloads carry no Mark of the Web, so SmartScreen doesn't step in.
  "When an update is ready": Download, then ask (default) / Install when I quit / Only tell me.
  Later in the dialog = install when Membrane quits (silently, no restart).
- **Debian** (`/usr/bin/membrane` with `/etc/apt/sources.list.d/membrane.sources` enabled): Update
  now runs, through `pkexec`, `apt-get update` for Membrane's source only, then
  `apt-get install --only-upgrade membrane`, and starts `/usr/bin/membrane --after-update`.
  The same update also arrives through Software updates / `apt upgrade`. The source can be
  switched off in Settings (pkexec again; sets `Enabled: no`).
- **Anything else** (a build run from a folder, the source switched off): the card says a new
  version is out and Download opens the release page.
- **After an update**: `<state>/update.toml` keeps the last version that ran; a newer one shows
  "Updated to x.y.z" once. It also keeps the last check time and a skipped version.

## Testing without a release

```sh
openssl genpkey -algorithm ed25519 -out test.pem
export MEMBRANE_UPDATE_KEY=$(openssl pkey -in test.pem -pubout -outform DER | tail -c 32 | base64)
# dist/ holds Membrane-9.9.0-setup-x64.exe and membrane_9.9.0-1_amd64.deb (anything will do)
packaging/update/latest.sh 9.9.0 dist test.pem
# point the asset URLs at the local server and sign again
sed -i 's#https://github.com/Nukvah/membrane/releases/download/v9.9.0/#http://127.0.0.1:8765/#' dist/latest.json
openssl pkeyutl -sign -inkey test.pem -rawin -in dist/latest.json | base64 -w0 > dist/latest.json.sig
(cd dist && python3 -m http.server 8765) &
MEMBRANE_UPDATE_URL=http://127.0.0.1:8765/ MEMBRANE_TEST_UPDATE_KIND=windows target/debug/membrane --state /tmp/st
```

`MEMBRANE_TEST_UPDATE_KIND` = `windows` / `apt` / `manual` pretends to be installed that way.

All three variables (with `MEMBRANE_UPDATE_URL` and `MEMBRANE_UPDATE_KEY`) work in debug
builds only (`cargo build`, not `--release`). A release build always checks the real address
with the built-in key, so nobody who can set environment variables on a user's computer can
make it accept an update.
