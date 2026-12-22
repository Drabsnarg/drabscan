# drabscan

<!-- PLACEHOLDER: Drabsnarg writes the first line of the introduction here. -->

drabscan shows what is using your disk space by codec, project and age. It is a
command line program for Windows, macOS and Linux, made with video projects on a
NAS or network share in mind.

It was built with [Claude Code](https://claude.com/claude-code).

> This is the first version. There is no window and no installer yet.

## What it answers

- **Which codecs fill the drive?** ProRes, DNxHR, H.264, HEVC and many more, read
  from the start of each file and not guessed from its name.
- **Which projects are the biggest?** A project is a top-level folder. `--depth`
  looks further down.
- **How old is it all?** By the date each file last changed.
- **What can I archive to free 10 TB?** The projects nobody has changed for the
  longest time, until they add up.
- **Where is that file?** Search by name.

Answers come from a saved scan, so they do not touch the drive again.

## Use it

```
drabscan drives                      list drives, and which have been scanned
drabscan scan D:\Projects            scan a folder, a drive or a share
drabscan report                      space by codec, project and age
drabscan archive 10TB                what to archive to free 10 TB
drabscan find "harbor interview"     find files and folders by name
drabscan unread                      folders that could not be read
```

An example with made-up projects:

```
> drabscan archive 5TB
Archive these 3 projects to free 5.1 TB. Each has been unchanged for at least 183 days.

Longest unchanged first
      Size   Share        Files  Last change     Name
    1.8 TB   35.1%        2,400  8.1 years ago   Project 0237
    1.7 TB   32.6%        2,400  8.1 years ago   Project 0105
    1.6 TB   32.3%        2,400  8.0 years ago   Project 0299
```

Scan again whenever you like. A second scan opens only the media files whose
size or date changed. If a scan is stopped while it reads codecs, the next one
carries on from the last save. It saves about every 15 seconds.

## What it will not do

- **Change your files.** It only reads.
- **Scan a network drive by itself.** Network drives are listed as "not scanned"
  until you name one. A local scan skips any share mounted inside it and says so.
- **Hide gaps.** Folders it could not read, and drives it left out, are named
  below the totals.
- **Send anything anywhere.** Scans stay on your computer: in
  `%LOCALAPPDATA%\drabscan` on Windows, `~/Library/Application Support/drabscan`
  on macOS and `~/.local/share/drabscan` on Linux. `--data` picks another folder.

## Good to know

- Sizes are the sizes of the files, in decimal units: 1 TB is 1,000,000,000,000
  bytes. Windows Explorer calls 1,099,511,627,776 bytes 1 TB, so its numbers look
  smaller. A file with several hard links counts once for each.
- Links are not followed, so nothing is counted twice through them.
- Files that OneDrive or iCloud keep online only are counted, but never opened,
  because opening one would download it.
- drabscan works from a normal account and sees what that account can see.

## Build it

With [Rust](https://rust-lang.org) 1.88 or later:

```
cargo build --release
```

The program is then in `target/release`. Run the tests with `cargo test`, or on
Windows with `scripts/test.ps1`, in Windows PowerShell 5.1 or PowerShell 7.

## License

MIT. See [LICENSE](LICENSE).
