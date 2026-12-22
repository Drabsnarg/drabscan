# Handoff

Release 1, the media report. Written 2026-12-22.

## Done

A command line program with six commands: `drives`, `scan`, `report`, `archive`,
`find` and `unread`. All of it is new code. Every sample and example is made up.

| Done check from the plan | Answer | How it was checked |
| --- | --- | --- |
| Local folder and network share, normal account, on all three systems | Linux only | Real sshfs shares, scanned from an account without admin rights. Windows was tried in Wine only. macOS compiles but has not run |
| A connected share that was not picked is listed and not read | Linux yes | `scripts/check-network-linux.sh` records every file call. In Wine, a network drive letter is listed as "not scanned" |
| A local scan skips a share mounted inside it | Linux yes | Same script, plus a test that runs on every system with a pretend mount |
| Picking one share scans that one only | Linux yes | Same script |
| File count and bytes match the system's count | Linux yes | 77,236 files, equal to `find`. `scripts/test.ps1` does the same on Windows |
| ProRes, DNxHR, H.264 and HEVC are named correctly | Yes | `tests/codecs.rs`, and MediaInfo agrees on eight ProRes, DNx and MPEG-2 samples |
| Each breakdown adds up to the full size, with an "other" row | Yes | `tests/scan.rs` |
| Every unreadable folder is listed | Linux yes | `tests/scan.rs` and `tests/cli.rs`. They need a non-root account |
| A million files: archive question and search under 1 second | Yes | 0.08 s and 0.11 s including startup; 0.41 s for `*.txt`. See `examples/made_up_index.rs` |
| When 1% of the media changes, only those files are opened | Yes | `tests/scan.rs` |
| Timed beside WinDirStat on one share and machine | **No** | Needs a Windows PC |
| Tests pass on macOS, Linux, and Windows in both PowerShells | Linux only | All tests also pass as a Windows build in Wine. `scripts/test.ps1` ran in PowerShell 7 on Linux, never in 5.1 |
| README says Claude Code, license is MIT | Yes | |
| Everything is made up, nothing from a workplace | Yes | Samples come from `scripts/make-samples.sh` |
| Separate review passed, and publishing approved | **No** | Next step |

## Choices that differ from the plan

- **Codecs are read by our own code, not the MediaInfo library.** This keeps the
  program one small file per system with nothing to install beside it. The cost
  is coverage: MediaInfo knows more rare formats. Those show up as `Unlisted
  codec "xxxx"` or "codec not recognized" and still count in every total.

## Next

1. A separate review of this branch.
2. The first line of the README introduction, which Drabsnarg writes.
3. After a yes to push: `.github/workflows/ci.yml` runs the tests on real
   Windows (PowerShell 5.1 and 7), macOS and Linux. It has never run.
4. On a Windows PC: scan a share, then time drabscan and WinDirStat on that share,
   each twice, and write down both second runs. Until then no speed claims.
5. On a Mac: `drives` with a share connected, then a scan of `/`, which should
   skip the share and count `/Users` once.

## Open risks

- A file whose content changes while its size and date stay the same keeps its old
  codec. `scan --recheck` opens everything again.
- A scan stopped while it is still listing files starts over. Once it reads
  codecs, it saves about every 15 seconds and carries on from there.
- A share that hangs without failing makes the scan wait for as long as the
  system does.
- On Linux, unknown file systems count as network drives. That errs toward asking.
- Search on macOS may miss accented names, which some disks store in a split form.
- Memory for a million files is about 110 MB. The plan hopes for 50 MB.

## Commands

```
cargo test                        all tests; run them without root
scripts/test.ps1                  the Windows gate, in 5.1 and in 7
sudo scripts/check-network-linux.sh target/release/drabscan <account>
cargo run --release --example made_up_index -- <data folder>
```
