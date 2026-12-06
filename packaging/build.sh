#!/bin/sh
# Builds Membrane's release packages into target/package/. Run from anywhere in the repo.
#
#   packaging/build.sh licenses          THIRD-PARTY-LICENSES.txt (needs cargo-about)
#   packaging/build.sh deb               membrane_VERSION-1_amd64.deb (needs cargo-deb)
#   packaging/build.sh windows EXE       Membrane-VERSION-setup-x64.exe from a built membrane.exe
#                                        (needs NSIS's makensis; works on Linux too)
#
# See packaging/README.md.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
out="$root/target/package"
mkdir -p "$out"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/crates/membrane-app/Cargo.toml" | head -n 1)

licenses() {
    lic="$out/THIRD-PARTY-LICENSES.txt"
    cargo about generate --manifest-path "$root/Cargo.toml" \
        -c "$root/packaging/about.toml" "$root/packaging/about.hbs" -o "$lic"
    app="$root/crates/membrane-app"
    {
        printf '\n%s\n' "------------------------------------------------------------------------------------------"
        printf '%s\n' "Fonts: Figtree and Atkinson Hyperlegible Mono (SIL Open Font License 1.1)"
        printf '%s\n\n' "------------------------------------------------------------------------------------------"
        cat "$app/ui/fonts/OFL.txt"
        printf '\n\n'
        cat "$app/ui/fonts/OFL-AtkinsonHyperlegibleMono.txt"
        printf '\n%s\n' "------------------------------------------------------------------------------------------"
        printf '%s\n' "Country flags: drawn from flag-icons (MIT)"
        printf '%s\n\n' "------------------------------------------------------------------------------------------"
        cat "$app/data/flag-icons-LICENSE.txt"
        printf '\n%s\n' "------------------------------------------------------------------------------------------"
        printf '%s\n' "IP to country data: ip-location-db user-country tables (PDDL 1.0, public domain)"
        printf '%s\n' "------------------------------------------------------------------------------------------"
    } >> "$lic"
    echo "$lic"
}

case "${1:-}" in
licenses)
    licenses
    ;;
deb)
    licenses > /dev/null
    cargo deb --manifest-path "$root/crates/membrane-app/Cargo.toml" -p membrane-app \
        --output "$out/membrane_${version}-1_amd64.deb"
    ;;
windows)
    exe=${2:?"usage: build.sh windows path/to/membrane.exe"}
    exe=$(cd "$(dirname "$exe")" && pwd)/$(basename "$exe")
    lic=$(licenses)
    makensis -V2 -DVERSION="$version" -DEXE="$exe" -DLICENSES="$lic" \
        -DOUTFILE="$out/Membrane-${version}-setup-x64.exe" "$root/packaging/windows/membrane.nsi"
    echo "$out/Membrane-${version}-setup-x64.exe"
    ;;
*)
    sed -n '2,9p' "$0"
    exit 2
    ;;
esac
