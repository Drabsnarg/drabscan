#!/usr/bin/env bash
# Builds drabscan.app and the drabscan command, each for Intel and Apple silicon
# in one file, and an installer for them: dist/drabscan-<version>-mac.pkg, with its SHA-256.
# Runs on a Mac with Rust (rustup), the Xcode command line tools and PowerShell 7.
# The programs are signed ad hoc, not with a developer certificate.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=$(pwd)

version=$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)
[ -n "$version" ] || { echo "no version in Cargo.toml" >&2; exit 1; }

export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export MACOSX_DEPLOYMENT_TARGET=11.0

# Keeps the folders of this computer, such as the user folder, out of the
# programs. The last prefix that matches wins, so the home folder comes first.
separator=$'\x1f'
flags="--remap-path-prefix=$HOME=~"
for pair in "$CARGO_HOME=cargo" "$RUSTUP_HOME=rustup" "$repo=."; do
    flags+="$separator--remap-path-prefix=$pair"
done

targets=(x86_64-apple-darwin aarch64-apple-darwin)
rustup target add "${targets[@]}"
for target in "${targets[@]}"; do
    CARGO_ENCODED_RUSTFLAGS="$flags" cargo build --workspace --release --locked --target "$target"
done

work="$repo/target/mac"
stage="$work/root"
app="$stage/Applications/drabscan.app"
remover="$stage/Applications/Uninstall drabscan.app"
rm -rf "$work"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

universal() { # <program> <where to put it>
    lipo -create -output "$2" \
        "target/x86_64-apple-darwin/release/$1" "target/aarch64-apple-darwin/release/$1"
    lipo "$2" -verify_arch x86_64 arm64
}
window="$app/Contents/MacOS/drabscan-window"
command="$app/Contents/MacOS/drabscan"
universal drabscan-window "$window"
universal drabscan "$command"

# The same check as for Windows, told where the home folder is.
USERPROFILE="$HOME" pwsh -NoProfile -Command \
    "\$ErrorActionPreference = 'Stop'; ./scripts/check-built-paths.ps1 -Path 'target/mac/root/Applications/drabscan.app/Contents/MacOS/drabscan-window', 'target/mac/root/Applications/drabscan.app/Contents/MacOS/drabscan'"

# The notices script lists what is built for Windows. A copy of it, one folder
# below the top like the original, lists what is built for the Mac. The copy
# also lets through the Mac libraries that are MIT only and ship no licence
# file; their licence is added after it has run.
for wanted in 'x86_64-pc-windows-msvc' 'if ($l.Licence -notmatch'; do
    grep -qF "$wanted" scripts/third-party-notices.ps1 ||
        { echo "third-party-notices.ps1 changed: '$wanted' is not in it" >&2; exit 1; }
done
sed -e 's/x86_64-pc-windows-msvc/aarch64-apple-darwin/' \
    -e 's/the Windows programs/the Mac programs/' \
    -e "s/if (\$l\.Licence -notmatch/if (\$l.Name -notmatch '^(block2|dispatch|objc-sys|objc2(-[a-z0-9-]+)?)$' -and \$l.Licence -notmatch/" \
    scripts/third-party-notices.ps1 > target/third-party-notices-mac.ps1
notices="$work/THIRD-PARTY-NOTICES.txt"
pwsh -NoProfile -File target/third-party-notices-mac.ps1 -OutFile "$notices"
cat installer/mac-mit-notice.txt >> "$notices"

cp LICENSE "$notices" "$app/Contents/Resources/"

rustc --edition 2024 -O -o "$work/mac-icon" installer/mac-icon.rs
"$work/mac-icon" "$work/drabscan.iconset"
iconutil -c icns -o "$app/Contents/Resources/drabscan.icns" "$work/drabscan.iconset"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleExecutable</key><string>drabscan-window</string>
    <key>CFBundleIconFile</key><string>drabscan</string>
    <key>CFBundleIdentifier</key><string>io.github.drabsnarg.drabscan</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleName</key><string>drabscan</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>NSAppleEventsUsageDescription</key>
    <string>drabscan asks Finder to move apps you tick to the Trash.</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"

# "Uninstall drabscan", which sits beside the app.
osacompile -o "$remover" installer/mac/uninstall.applescript
cp installer/mac/uninstall.sh "$remover/Contents/Resources/"
cp "$app/Contents/Resources/drabscan.icns" "$remover/Contents/Resources/applet.icns"
plutil -replace CFBundleIdentifier -string io.github.drabsnarg.drabscan.uninstall "$remover/Contents/Info.plist"

# Joining the two builds needs a new signature. An app is signed last, as a
# whole, after everything inside it is in place.
for signed in "$command" "$app" "$remover"; do
    codesign --force --sign - "$signed"
    codesign --verify --deep --strict --verbose=2 "$signed"
done

# The command must at least start on this computer.
"$command" --version

# Without this, the installer would look for a copy of the app that was moved
# elsewhere and update that one.
pkgbuild --analyze --root "$stage" "$work/components.plist"
for at in 0 1; do
    plutil -replace "$at.BundleIsRelocatable" -bool NO "$work/components.plist"
done
pkgbuild --root "$stage" --scripts installer/mac/scripts --component-plist "$work/components.plist" --ownership recommended \
    --identifier io.github.drabsnarg.drabscan --version "$version" --install-location / \
    "$work/drabscan-component.pkg"

mkdir -p "$work/pages" dist
cp installer/mac/welcome.txt "$work/pages/"
cp LICENSE "$work/pages/LICENSE.txt"
pkg="drabscan-$version-mac.pkg"
productbuild --distribution installer/mac/distribution.xml --resources "$work/pages" \
    --package-path "$work" "dist/$pkg"
(cd dist && shasum -a 256 "$pkg" > "$pkg.sha256" && cat "$pkg.sha256")
echo "$repo/dist/$pkg"
