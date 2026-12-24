#!/usr/bin/env bash
# Installs a .deb, starts both programs, removes it and checks that nothing is
# left but the saved scans. For a test machine: it installs system-wide.
# Needs xvfb. Usage: sudo scripts/test-linux-package.sh dist/drabscan_<version>_amd64.deb
set -euo pipefail
deb=$(realpath "$1")
if dpkg -s drabscan > /dev/null 2>&1; then
    echo "drabscan is installed here already" >&2
    exit 1
fi
apt-get install -y -qq "$deb" > /dev/null
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/media"
echo hello > "$work/media/a.txt"
drabscan --version
drabscan --data "$work/data" scan "$work/media" | head -n 1

# The window has to come up and stay up.
xvfb-run -a drabscan-window --data "$work/data" > "$work/window.log" 2>&1 &
window=$!
sleep 6
if ! pgrep -x drabscan-window > /dev/null; then
    cat "$work/window.log" >&2
    echo "the window did not stay open" >&2
    exit 1
fi
pkill -x drabscan-window
wait "$window" || true

mapfile -t files < <(dpkg -L drabscan | while read -r f; do [ -d "$f" ] || echo "$f"; done)
[ "${#files[@]}" -ge 9 ] || { echo "only ${#files[@]} files were installed" >&2; exit 1; }
apt-get remove -y -qq drabscan > /dev/null
for file in "${files[@]}"; do
    [ ! -e "$file" ] || { echo "$file was left behind" >&2; exit 1; }
done
[ -n "$(ls "$work"/data/*.drabscan)" ] || { echo "the saved scan is gone" >&2; exit 1; }
echo "Installed, started, removed: ${#files[@]} files, none left."
