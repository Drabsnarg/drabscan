#!/usr/bin/env bash
# Checks the network drive rules on Linux against real mounts.
#
# Mounts two made-up shares with sshfs inside a local folder, then records every
# file the program opens. Needs root, sshfs, sshd and strace, and a normal
# account to scan with:
#
#     sudo scripts/check-network-linux.sh target/release/drabscan <account>
set -euo pipefail
program=$(realpath "$1")
account=$2
work=$(mktemp -d)
sshd_pid=
cleanup() {
  for share in "$work"/disk/mnt/*; do fusermount3 -u "$share" 2>/dev/null || umount "$share" 2>/dev/null || true; done
  [ -z "$sshd_pid" ] || kill "$sshd_pid" 2>/dev/null || true
  mountpoint -q "$work/disk/mnt/one" || mountpoint -q "$work/disk/mnt/two" || rm -rf "$work"
}
trap cleanup EXIT

samples=$(cd "$(dirname "$0")/../tests/fixtures" && pwd)
mkdir -p "$work"/{one/Harbor,two/Market,disk/local,disk/mnt/one,disk/mnt/two,data,data2}
cp "$samples"/prores_hq.mov "$samples"/dnxhr_hq.mov "$work/one/Harbor/"
cp "$samples"/h264.mp4 "$work/two/Market/"
cp "$samples"/hevc.mp4 "$work/disk/local/"
chmod 755 "$work"; chown -R "$account" "$work"/{data,data2,disk}

ssh-keygen -q -t ed25519 -N '' -f "$work/host"; ssh-keygen -q -t ed25519 -N '' -f "$work/key"
cp "$work/key.pub" "$work/allowed"; chmod 600 "$work/allowed"
mkdir -p /run/sshd
"$(command -v sshd)" -D -p 42022 -h "$work/host" -o ListenAddress=127.0.0.1 -o StrictModes=no \
  -o "AuthorizedKeysFile=$work/allowed" -o "Subsystem=sftp internal-sftp" -o PidFile=none \
  -o PermitRootLogin=yes -o UsePAM=no 2>"$work/sshd.log" &
sshd_pid=$!
for _ in $(seq 50); do (: </dev/tcp/127.0.0.1/42022) 2>/dev/null && break; sleep 0.1; done
connect() {
  local share=$1
  sshfs "root@127.0.0.1:$work/$share${2:-}" "$work/disk/mnt/$share" -p 42022 -o allow_other \
    -o "IdentityFile=$work/key,StrictHostKeyChecking=no,UserKnownHostsFile=/dev/null,LogLevel=ERROR"
}
connect one
connect two

as_user() { runuser -u "$account" -- env DRABSCAN_DATA="$work/data" "$@"; }
traced() { local log=$1; shift; as_user strace -f -qq -e trace=file,getdents64 -o "$work/data/$log" "$program" "$@"; }
check() { if eval "$2"; then echo "PASS  $1"; else echo "FAIL  $1"; failed=1; fi; }
failed=
mnt=$work/disk/mnt

traced drives drives >"$work/drives.txt"
check "both shares are listed as not scanned" '[ "$(grep -c "disk/mnt/.*network *not scanned" "$work/drives.txt")" = 2 ]'
check "listing drives touches neither share" '! grep -q "\"$mnt" "$work/data/drives"'

traced local scan "$work/disk" >"$work/local.txt"
check "scanning the local folder finds only the local file" 'grep -q "^1 file," "$work/local.txt"'
check "it names both shares as not included" 'grep -q "$mnt/one" "$work/local.txt" && grep -q "$mnt/two" "$work/local.txt"'
check "it asks nothing of either share" '! grep -Eq "\"$mnt/(one|two)" "$work/data/local"'

traced picked scan "$mnt/one" >"$work/picked.txt"
check "a picked share is scanned" 'grep -q "^2 files," "$work/picked.txt"'
check "the other share stays untouched" '! grep -q "\"$mnt/two" "$work/data/picked"'
check "it opens both media files" '[ "$(grep -Ec "openat.*Harbor/.*(mov|mp4)\"" "$work/data/picked")" = 2 ]'

traced again scan "$mnt/one" >"$work/again.txt"
check "a second scan opens no media files" '! grep -Eq "openat.*Harbor/.*(mov|mp4)\"" "$work/data/again"'

traced report report >"$work/report.txt"
check "the report touches no share" '! grep -Eq "\"$mnt/(one|two)" "$work/data/report"'
check "the report names the share it leaves out" 'grep -A3 "not included" "$work/report.txt" | grep -q "$mnt/two" && ! grep -A3 "not included" "$work/report.txt" | grep -q "$mnt/one "'
traced json report --json >"$work/json.txt"
check "the report for other programs touches no share" '! grep -Eq "\"$mnt/(one|two)" "$work/data/json"'
check "and does not name the share that was not picked" 'grep -q "\"format\"" "$work/json.txt" && ! grep -q "$mnt/two" "$work/json.txt"'
as_user "$program" drives >"$work/after.txt"
check "the drive list shows one scanned and one not" 'grep -q "mnt/one .*scanned just now" "$work/after.txt" && grep -q "mnt/two .*not scanned" "$work/after.txt"'

# Two equal photos on the scanned share, written through it so that it knows them.
printf 'made-up photo' | tee "$mnt/one/a.jpg" >"$mnt/one/b.jpg"
as_user "$program" scan "$mnt/one" >/dev/null
traced copies duplicates >"$work/copies.txt"
check "looking for duplicate photos touches no share" '! grep -Eq "\"$mnt/(one|two)" "$work/data/copies"'
check "it says how many it left out" 'grep -q "^2 photos on network drives were not read" "$work/copies.txt"'
traced around duplicates "$work/disk" >/dev/null
check "naming the folder around a share does not pick it" '! grep -Eq "openat.*\"$mnt/(one|two)" "$work/data/around"'
traced named duplicates "$mnt/one" >"$work/named.txt"
check "a named share has its photos compared" 'grep -q "2 copies" "$work/named.txt" && ! grep -q "\"$mnt/two" "$work/data/named"'
check "each is opened to be read and never to be written" 'grep -q "openat.*a.jpg\".*O_RDONLY" "$work/data/named" && ! grep -Eq "O_WRONLY|O_RDWR|O_CREAT|rename|unlink" "$work/data/named"'
rm "$mnt"/one/{a,b}.jpg
as_user "$program" scan "$mnt/one" >/dev/null

# Unmounted, the folder of a share is still there, and empty.
fusermount3 -u "$mnt/one"
status=0; as_user "$program" scan "$mnt/one" >"$work/gone.txt" 2>&1 || status=$?
check "a scan of a disconnected share is refused" '[ $status = 1 ] && grep -q "not connected" "$work/gone.txt"'
check "and its last scan is kept" 'as_user "$program" report "$mnt/one" --by codec | grep -q "ProRes 422 HQ"'

# A rescan of the folder around a disconnected share keeps the share's files.
as_user "$program" scan "$work/disk" >/dev/null
check "a rescan of the parent keeps the disconnected share" 'as_user "$program" report "$mnt/one" --by codec | grep -q "ProRes 422 HQ" && as_user "$program" report "$work/disk" --by codec | grep -q "ProRes 422 HQ"'

# Local files put into the share's empty folder count beside the share's own.
printf 'local' >"$mnt/one/local.bin"
as_user "$program" scan "$work/disk" >/dev/null
check "local files in the empty folder are found" 'as_user "$program" find local.bin | grep -q "local.bin" && as_user "$program" report "$mnt/one" --by codec | grep -q "ProRes 422 HQ"'
rm "$mnt/one/local.bin"

# The same share, reconnected under a slightly different address.
connect one
as_user env DRABSCAN_DATA="$work/data2" "$program" scan "$mnt/one/Harbor" >/dev/null
fusermount3 -u "$mnt/one"
connect one /
cp "$samples"/h264.mp4 "$work/one/Harbor/later.mp4"
sleep 1
as_user env DRABSCAN_DATA="$work/data2" "$program" scan "$mnt/one" >/dev/null
check "a new address does not hide the newer scan" 'as_user env DRABSCAN_DATA="$work/data2" "$program" find later | grep -q later.mp4'
fusermount3 -u "$mnt/one"

# A share that is connected while a slow local scan is running.
fusermount3 -u "$mnt/two"
as_user mkdir -p "$work/disk/busy"
as_user bash -c 'cd "$1"; for a in {1..60}; do mkdir -p $a/{1..50}; done' _ "$work/disk/busy"
as_user strace -f -qq -e trace=file,getdents64 --inject=getdents64:delay_enter=2000 -o "$work/data/during" \
  "$program" scan "$work/disk" --readers 1 >"$work/during.txt" &
scan=$!
sleep 1; connect two; wait $scan
check "a share connected during a scan is named" 'grep -q "$mnt/two" "$work/during.txt"'
check "and none of its files is counted" 'grep -q "^1 file," "$work/during.txt" && ! grep -q "Market" "$work/data/during"'
[ -z "$failed" ] || { tail -n +1 "$work"/*.txt; exit 1; }
