# Releasing updates

The app's updater (docs/design/updater/README.md) reads two things this repository publishes:

1. `latest.json` + `latest.json.sig` on every release (package.yml, `latest.sh`), signed with
   Ed25519. Public key: `PUBLIC_KEY` in `crates/membrane-app/src/update.rs`.
2. A Debian package source on GitHub Pages, `https://nukvah.github.io/membrane/apt/`
   (apt-repo.yml), signed with OpenPGP. Public key: `packaging/linux/membrane-archive-keyring.gpg`,
   installed by the .deb together with `packaging/linux/membrane.sources`.

## One-time setup (repository owner)

- Settings › Secrets and variables › Actions › New repository secret:
  - `UPDATE_SIGNING_KEY`: the Ed25519 private key, the whole PEM text.
  - `APT_SIGNING_KEY`: the OpenPGP private key, the whole armored text.
  Keep a private copy of both: a lost key means updates can no longer be signed for the
  versions already out there.
- Settings › Pages › Build and deployment › Source: **GitHub Actions**.
- Then run Actions › Package source › Run workflow once, so the source exists (empty until the
  first release is published). Until it exists, `apt update` on a machine with the new .deb
  reports a 404 for it.

## Each release

1. Bump `version` in `crates/membrane-app/Cargo.toml` and add `docs/releases/X.Y.Z.md`: its
   `- ` lines are the app's What's new.
2. Push the tag `vX.Y.Z`. Packages builds both packages and drafts the release with them,
   `latest.json` and `latest.json.sig`.
3. Publish the draft. From that moment apps see the update (within a day, or at once with
   Check now), and Package source puts the .deb into the apt source.

A draft or a pre-release is never offered.
