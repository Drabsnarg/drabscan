#!/usr/bin/env bash
# Builds dist/drabscan_<version>_amd64.deb for Ubuntu, Debian and their relatives,
# with its SHA-256. Needs Rust, PowerShell 7, dpkg-deb and libasound2-dev. The system it is built
# on sets the oldest one it runs on, so releases are built on Ubuntu 22.04.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=$(pwd)

version=$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)
[ -n "$version" ] || { echo "no version in Cargo.toml" >&2; exit 1; }
[ "$(dpkg --print-architecture)" = amd64 ] || { echo "only for 64-bit Intel and AMD" >&2; exit 1; }
name=io.github.drabsnarg.drabscan

export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"

# Keeps the folders of this computer, such as the home folder, out of the
# programs. The last prefix that matches wins, so the home folder comes first.
separator=$'\x1f'
flags="--remap-path-prefix=$HOME=~"
for pair in "$CARGO_HOME=cargo" "$RUSTUP_HOME=rustup" "$repo=."; do
    flags+="$separator--remap-path-prefix=$pair"
done
CARGO_ENCODED_RUSTFLAGS="$flags" cargo build --workspace --release --locked

work="$repo/target/linux"
stage="$work/deb"
rm -rf "$work"
docs="$stage/usr/share/doc/drabscan"
install -d "$stage/DEBIAN" "$docs" "$stage/usr/share/applications"
install -D -m 755 -t "$stage/usr/bin" target/release/drabscan target/release/drabscan-window

USERPROFILE="$HOME" pwsh -NoProfile -Command \
    "\$ErrorActionPreference = 'Stop'; ./scripts/check-built-paths.ps1 -Path 'target/release/drabscan', 'target/release/drabscan-window'"

# The notices script lists what is built for Windows; a copy of it lists what is
# built for Linux.
for wanted in 'x86_64-pc-windows-msvc' 'the Windows programs'; do
    grep -qF "$wanted" scripts/third-party-notices.ps1 ||
        { echo "third-party-notices.ps1 changed: '$wanted' is not in it" >&2; exit 1; }
done
sed -e 's/x86_64-pc-windows-msvc/x86_64-unknown-linux-gnu/' \
    -e 's/the Windows programs/the Linux programs/' \
    scripts/third-party-notices.ps1 > target/third-party-notices-linux.ps1
pwsh -NoProfile -File target/third-party-notices-linux.ps1 -OutFile "$docs/THIRD-PARTY-NOTICES.txt"
cp LICENSE "$docs/copyright"

# The icon the window draws for itself, as on a Mac.
rustc --edition 2024 -O -o "$work/icon" installer/mac-icon.rs
"$work/icon" "$work/icons" linux
for side in 16 24 32 48 64 128 256 512; do
    install -D -m 644 "$work/icons/$side.png" \
        "$stage/usr/share/icons/hicolor/${side}x${side}/apps/$name.png"
done

cat > "$stage/usr/share/applications/$name.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=drabscan
Comment=See what is using your disk space
Exec=drabscan-window
Icon=$name
Terminal=false
Categories=System;Filesystem;
Keywords=disk;space;storage;codec;search;
StartupWMClass=$name
DESKTOP

# The oldest C library that has everything the programs ask for.
libc=$(objdump -T "$stage"/usr/bin/* | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -Vu | tail -n 1)
[ -n "$libc" ] || { echo "no C library version found" >&2; exit 1; }
size=$(du -sk "$stage/usr" | cut -f 1)
# The libraries after libgcc are opened by the window when it starts, so no tool
# finds them in the programs. The portal is what asks for a folder.
cat > "$stage/DEBIAN/control" <<CONTROL
Package: drabscan
Version: $version
Architecture: amd64
Maintainer: Drabsnarg <129445700+Drabsnarg@users.noreply.github.com>
Installed-Size: $size
Depends: libc6 (>= $libc), libgcc-s1, libasound2 | libasound2t64, libegl1, libgl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-egl1
Recommends: curl, xdg-desktop-portal, xdg-utils
Suggests: ffmpeg
Section: utils
Priority: optional
Homepage: https://github.com/Drabsnarg/drabscan
Description: See what is using your disk space
 Shows drives as a ring of folders and by codec, project and age, with a search
 over the saved scan. Network drives are read only when you pick them.
 .
 Free under the MIT License, without warranty of any kind.
CONTROL

find "$stage" -type d -exec chmod 755 {} +
find "$stage/usr/share" "$stage/DEBIAN" -type f -exec chmod 644 {} +
mkdir -p dist
deb="drabscan_${version}_amd64.deb"
dpkg-deb --root-owner-group -Zxz --build "$stage" "dist/$deb"
(cd dist && sha256sum "$deb" > "$deb.sha256" && cat "$deb.sha256")
echo "$repo/dist/$deb"
