#!/usr/bin/env bash
# Installs the Mac package, starts both programs, runs the removal and checks
# that nothing is left. For a test machine: it installs system-wide.
# Usage: scripts/test-mac-package.sh dist/drabscan-<version>-mac.pkg
set -euo pipefail
app=/Applications/drabscan.app
remover="/Applications/Uninstall drabscan.app"
command=/usr/local/bin/drabscan
for path in "$app" "$remover" "$command"; do
    [ ! -e "$path" ] || { echo "$path is here already" >&2; exit 1; }
done
# The folders it installs into belong to others too, such as Homebrew.
owners() { stat -f '%N %Su:%Sg %Lp' /Applications /usr/local /usr/local/bin; }
before=$(owners)
sudo installer -pkg "$1" -target /
[ "$(owners)" = "$before" ] || { echo "folders changed: $before, now $(owners)" >&2; exit 1; }
echo "$before"
codesign --verify --deep --strict "$app"
codesign --verify --deep --strict "$remover"
"$command" --version
# Nobody but an administrator may change what runs as one.
script="$remover/Contents/Resources/uninstall.sh"
[ "$(stat -f %Su "$script")" = root ] || { echo "$script is not root's" >&2; exit 1; }

open "$app"
sleep 8
pgrep -x drabscan-window > /dev/null || { echo "the window did not stay open" >&2; exit 1; }

sudo /bin/sh "$script"
for path in "$app" "$remover" "$command"; do
    [ ! -e "$path" ] && [ ! -L "$path" ] || { echo "$path was left behind" >&2; exit 1; }
done
! pgrep -x drabscan-window > /dev/null || { echo "the window is still open" >&2; exit 1; }
! pkgutil --pkg-info io.github.drabsnarg.drabscan > /dev/null 2>&1 ||
    { echo "the Mac still lists the package" >&2; exit 1; }
echo "Installed, started, removed, nothing left."
