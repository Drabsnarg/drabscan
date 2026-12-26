# drabscan

*Know what is down there.*

Drabscan is a file scanner that shows drive status in a visually intuitive and
easily navigable way, including NAS drives if selected, alongside a file index
that can help manage those files.

It shows what is using your disk space by codec, file type, project and age, on
Windows, macOS and Linux. It is made with video projects on a NAS or network share in mind.

It was built with [Claude Code](https://claude.com/claude-code).

## What it answers

- **Which codecs fill the drive?** ProRes, DNxHR, H.264, HEVC and many more, read
  from the start of each file and not guessed from its name.
- **What is the rest?** Space by file type: pictures, archives, programs and more, and a
  row of its own for any ending drabscan has no name for, such as `.vmdk`.
- **Which projects are the biggest?** A project is a top-level folder. `--depth`
  looks further down.
- **How old is it all?** By the date each file last changed.
- **What can I archive to free 10 TB?** The projects nobody has changed for the
  longest time, until they add up.
- **Where is that file?** Search by name, type, size, date or codec.
- **Which files are there twice?** Those with exactly the same content, whatever their names.
- **How full is each drive?** Free space, for the drives of this computer.

Answers come from a saved scan, so they do not touch the drive again. The search for duplicates
is the exception: it has to read the files that share their length with another.

## Get it

Pick your download on the [Releases page](https://github.com/Drabsnarg/drabscan/releases):

| System | Download | Then |
| --- | --- | --- |
| Windows 10 and 11, 64-bit | `drabscan-setup-<version>.exe` | Run it and follow the window. It needs no administrator. |
| macOS 11 or later, Intel and Apple silicon | `drabscan-<version>-mac.pkg` | Open it and follow the window. |
| Ubuntu 22.04 or later, Debian 12 or later, 64-bit Intel or AMD | `drabscan_<version>_amd64.deb` | Open it with the software installer, or run `sudo apt install ./drabscan_<version>_amd64.deb`. |

**The downloads are not signed**, because nobody has paid Microsoft or Apple to
vouch for them, so the first time your system objects:

- **Windows** says "Windows protected your PC". Choose More info, then Run anyway.
- **macOS** says it could not verify the package. Choose Done, open System
  Settings > Privacy & Security, and choose Open Anyway.

Each release lists the SHA-256 of its files, so you can check that yours is the
one that was built here. The files are built by this repository's own Actions.

To let drabscan read every folder on a Mac, add it in System Settings > Privacy &
Security > Full Disk Access.

To update, run the newer download over the installed one. Your scans stay. "Updates" at the
top of the window says whether there is a newer version, once you ask it to check. Tick "Check
for updates when drabscan opens" there to have it look by itself. It offers you the download
page and never downloads or installs anything. Version 1.1.0 and older have no such check.

### Build it yourself

You need [Rust](https://rust-lang.org/tools/install) 1.95 or later and
[Git](https://git-scm.com). On Windows, the Rust installer also offers the
Microsoft build tools it needs. The same three commands work on all systems:

```
git clone https://github.com/Drabsnarg/drabscan
cd drabscan
cargo build --release
```

On Ubuntu and Debian, `sudo apt install libasound2-dev` first, for the sound of the player.

That makes two programs in `target/release`, each a single file that needs no
administrator rights: `drabscan-window` is the window, and `drabscan` is the same
thing for a terminal. On Windows their names end in `.exe`.

These scripts build the downloads into `dist`:

| Download | Script | Needs, besides Rust |
| --- | --- | --- |
| Windows | `powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1` | [Inno Setup](https://jrsoftware.org/isdl.php) |
| Mac | `bash scripts/build-mac.sh` | Xcode command line tools, PowerShell 7 |
| Linux | `bash scripts/build-linux.sh` | PowerShell 7, `libasound2-dev` |

## The window

Open drabscan, tick a drive and choose "Scan ticked drives", or choose "Scan a
folder…". A network drive is read only if you tick it or pick a folder on it, and
a scan can be cancelled. There are four views: Folders (the ring), Files (lists
and search), Split (both) and Apps.

When drabscan opens, it shows the last scans at once and brings those of this
computer's own drives up to date in the background. A tick under Drives turns that
off. A scan that also holds a disk which is not connected waits until it is.
Network drives never take part: each has a Refresh button under Drives, and the
top of the window says how old the scans are.

- **The ring** is your folders, largest first. Click a slice to go into it, and
  "Up a level" or the middle to go back. Point at a slice to see its name and
  size. Among several scanned drives each has a slice wide enough to click, so a
  small network share shows a little larger than to scale.
- **Find** lists every file and folder and narrows as you type. The kind buttons
  can be pressed together, such as Video and Folders. Advanced holds the rest:
  codecs, dates, drives, type, size, and matching by case, whole word or folder
  name. You can save a set of filters under a name, or type them, as shown under
  [Search](#search).
- **Codec, File type, Project and Age** are the four breakdowns. Click a row to list its
  files. File type goes by the ending of the name alone, for every file. It shows the 500
  largest types and sums the rest, and exporting the list writes them all.
- **Free up space** suggests which projects to move away to free the space you
  name. It moves nothing.
- **Duplicates** lists files that are there more than once. See [below](#find-duplicates).
- **Not scanned** lists what was not read, and what the total leaves out.
- **Apps** lists installed apps on Windows and a Mac. Tick several and confirm,
  and on Windows each one's own uninstaller runs in turn, after you have seen what
  will be run. On a Mac, Finder moves each to the Trash, where you can put it
  back; Apple's own apps are not listed. History keeps what happened.

The list shows as details, tiles or icons, with a preview of the chosen item. For a video
or sound file the preview also shows [what it says about itself](#what-a-video-says-about-itself).
A preview or thumbnail reads the file, and nothing is run or changed by it. Files
kept online only are left alone, and on a network drive only the file you click
is read, never one you pass with the arrow keys. A folder can be listed with everything in it or "This folder only".

Right-click a line or a slice to open its folder, copy its path or save the list
for a spreadsheet, codecs included. Saving a list never replaces a file that is already there.

### What a video says about itself

Choose a video or sound file to see its codec and profile, picture size, frame rate, bit
depth and chroma, colour and HDR, duration, first timecode, data rate and sound tracks.
MOV, MP4, MXF, MKV, WebM, AVI, WAV, transport streams and MPEG-2 files say most of these.
Other formats show their codec. What a file does not say is left out and not guessed, and
sound tracks of `.mpg` and `.vob` files are not listed.

The picture comes from Windows or macOS. Neither draws every professional format, and Linux
has no common way to ask. For those, drabscan uses [FFmpeg](https://ffmpeg.org) if you have
installed it yourself: it asks FFmpeg for one frame of the video you chose, and stops it
after 15 seconds. FFmpeg is not part of drabscan.

### Change files

In the list, click a file or folder to choose it, with Ctrl (Command on a Mac) to add one and
with Shift for all in between. Then use the buttons below the list, or a right-click:

- **Rename** one of them.
- **Copy to** or **Move to** another folder.
- **Move to Recycle Bin**, or Trash on a Mac and Linux.

Each one first shows what it would do, with every path, and waits for a yes. These hold for all:

- **Nothing is replaced.** Where a name is taken, the item is left alone, or gets a number if you
  tick that.
- **Nothing is deleted for good.** drabscan has no such command. A drive without a Recycle Bin or
  Trash refuses, and the file stays. For something too big for its Recycle Bin, Windows itself asks
  whether to delete it for good: say no to keep it. If you say yes, drabscan says so and logs it.
- **On a network drive nothing is deleted**, since there may be no Recycle Bin there. Renaming,
  copying and moving work, and drabscan says so first, as others may be using the files.
- **A move to another drive** copies each item and then puts the original in the Recycle Bin, so its
  room is free once you empty that. An original on a network drive stays where it is.
- **A copy counts only when it is whole.** drabscan waits until each file is on the drive, and then
  looks once more at everything it copied from. If any of it changed meanwhile, the copy is removed
  and the original stays. Making sure takes time with many small files.
- **What changed after you were asked** is left alone. So are whole drives, system folders, your
  home folder itself and the folder with drabscan's scans.

There is no undo button yet. The Recycle Bin or Trash can put things back, and the log says what went
where. A copy that is stopped or fails is removed. If drabscan itself is stopped in the middle of
one, a hidden `.drabscan-copy-…` may stay in the folder you were copying to, and you can delete it.
Files kept online only are not copied or deleted. On a Mac, a copy stops only between two files.

After a change on this computer's drives, drabscan scans that folder again by itself. For a network
drive, use its Refresh button; until then the list shows what has gone in a dim colour.

### Find duplicates

"Duplicates" compares the files in your scans and lists each set of copies, the one with the most
extra space first. "Photos only" looks at pictures and camera raw files and leaves out the rest. It
is only a list: nothing in it moves, renames or deletes a file.

- **Copies are exactly the same**, byte for byte, whatever their names and dates. A photo that was
  resized, or a film that was converted, is another file here, even if it looks the same.
- **It reads files.** Only those that share their length with another are read, and most of them no
  further than their start. True copies are read whole, so large ones take a while. You can stop it.
- **A network drive is read only if you tick it** there, each time you open drabscan. Files kept
  online only are not downloaded, and it says how many it left out.
- Two names of one file (hard links) are not two copies, as deleting one would free nothing. Empty
  files are left out.
- It goes by the last scan, so scan again first if you have added files since. A file that
  changed or went since then is named and left out.

Programs, and Windows itself, keep copies on purpose, so a copy in one of their folders is best left
alone. To see only your own files, scan only your own folders, or name one in a terminal:
`drabscan duplicates D:\Projects`, with `--photos` for photos only.

### Play a film

Choose a film or sound file in Find and press "Play", in the preview or with a
right-click. Nothing plays by itself, and a file on a network drive is read only once
you press it.

drabscan plays with [FFmpeg](https://ffmpeg.org/download.html), a free program you
install yourself. It reads nearly every format, ProRes, DNxHR and MXF among them.
drabscan does not contain it, and says so if it cannot find it. On Windows, `winget install
ffmpeg` gets it, on a Mac with [Homebrew](https://brew.sh) `brew install ffmpeg`, and on Ubuntu
or Debian `sudo apt install ffmpeg`. Without it, "Open in your usual player" still hands
common films and sounds to the player your system uses.

The picture is made to fit 1280 by 720 and shows at most 60 frames a second, so it is for seeing
what a clip is and not for judging its quality. HDR is not converted and looks pale. If your
computer cannot keep up, it plays slower and keeps picture and sound together. Camera
raw files may not play.

### Search

These work in the window and in a terminal, in any mix:

| Type | To find |
| --- | --- |
| `harbor interview` | names with both words |
| `harbor\|market` | names with either word |
| `*.mov` | names that fit a pattern |
| `-proxy` | names without the word |
| `ext:mov,mxf` | these file types |
| `codec:prores\|dnxhr` | either codec |
| `type:pictures\|video` | these types: video, audio, pictures, documents, archives or programs; or `type:file`, `type:folder` |
| `size:>1GB` | larger than that |
| `age:>6m` | not changed for six months |
| `date:2025-01-31` | changed on that day, or in `date:2025-01` or `date:2025` |
| `date:2025-01..2025-06` | changed from the first to the last of these, both counted |
| `date:>2025-06`, `date:<2025` | changed after, or before |
| `in:name` | in a folder with that name |

There are no spaces around a `|`. In a terminal, put quotes around anything with `|`, `<`,
`>` or `*` in it.

### Keys

| Key | What it does |
| --- | --- |
| Ctrl+F, or Command+F on a Mac | Goes to the search box |
| Arrow keys | Move through the list, also while you type a search |
| Enter | Lists a folder, or shows a file in its folder |
| Alt+Up | Goes up a level |
| F2 | Renames the chosen item, after asking |
| Delete, or Command+Backspace on a Mac | Moves what is chosen to the Recycle Bin or Trash, after asking |
| Space | In the player: plays or pauses |
| Left and Right | In the player: five seconds back or on |
| `,` and `.` | In the player: one frame back or on |
| Escape | Closes the player |

## In a terminal

The `drabscan` program does the same in a terminal. The Mac and Linux downloads
put it where a terminal finds it. On Windows it is in the folder drabscan was
installed in, usually `%LOCALAPPDATA%\Programs\drabscan`: open a terminal there and
type `.\drabscan` in place of `drabscan`.

```
drabscan drives                      list drives, how full they are and which are scanned
drabscan scan D:\Projects            scan a folder, a drive or a share
drabscan report                      space by codec, file type, project and age
drabscan archive 10TB                what to archive to free 10 TB
drabscan find "harbor interview"     find files and folders by name
drabscan duplicates                  files that are there more than once
drabscan info A001.mov               codec, size, frame rate, colour and sound of a file
drabscan unread                      folders that could not be read
```

`drabscan help scan` shows the options of a command, here of `scan`. Put `--` before a
`-word` to search without a word.

Add `--json` to `drives`, `report`, `archive`, `find`, `duplicates`, `info` or `unread` for an answer that
other programs can read. Sizes are in bytes and times in universal time. Lists stop at `--limit`
and say how much they left out. Network drives you never picked are only counted there and not
named, except in `drives`.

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

A network drive is read 4 folders or files at a time, and a local drive 8, to leave room for
others on the network. `drabscan scan --readers` changes that.

## Check installed apps (Windows)

A separate script, so it never waits on a scan. It lists installed apps with size, install date and
last launch where Windows records them, what starts with Windows, and shortcuts on the desktop that
point at nothing. It only reads; you choose what to uninstall.

```
powershell -ExecutionPolicy Bypass -File scripts\check-apps.ps1
```

The report goes to `drabscan-apps` in your user folder, or to `-OutDir`. It names what is on your
computer, so look it over before you share it.

## What it will not do

- **Change a file without asking.** Scanning, searching and the reports only read, and so does
  the whole terminal program. Two things in the window change something, each only for what you
  chose and confirmed: [Change files](#change-files), and the Apps view, which runs the
  uninstallers of apps on Windows or moves them to the Trash on a Mac.
- **Scan a network drive by itself.** Network drives are listed as "not scanned"
  until you name one. A local scan skips any share mounted inside it and says so.
- **Hide gaps.** Folders it could not read, and drives it left out, are named
  below the totals.
- **Send anything about you or your files.** Everything stays on your computer. The window
  goes on the internet for one thing, the check for updates, and only when you choose "Check
  now" or have ticked the box for it, which starts unticked. The check asks github.com for the
  number of the newest version. Like any website, GitHub sees your internet address, and that
  the question came from drabscan. Windows may also ask the company that issued GitHub's
  certificate whether it is still valid. "Get FFmpeg" and "Open the download page" open a page in
  your browser. The terminal program never goes on the internet.
- **Update itself.** The downloads are not signed, so drabscan could not tell a genuine one
  from a tampered one. It shows you the page, and you decide.

## Files it keeps

drabscan saves one file per scanned folder, about 50 MB for a million files:

| System | Folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\drabscan` |
| macOS | `~/Library/Application Support/drabscan` |
| Linux | `~/.local/share/drabscan` |

`--data` picks another folder. While it saves, a temporary file sits beside the
real one. If a scan is killed at that moment, a later scan removes the leftover
once it is an hour old. It leaves nothing anywhere else.

The same folder holds a log, `drabscan.log`, for finding out what went wrong. It
records when each scan ran, which folder it scanned, what it skipped and what it
could not read, and each file you renamed, copied, moved or put in the Recycle Bin. It
contains names of folders and files, so look it over before you share it. It
is never sent anywhere. At 1 MB it becomes `drabscan.old.log` and a new one
starts, so the two stay near 2 MB.

## Remove it

- **Windows:** uninstall drabscan from Settings > Apps. It asks whether to delete the
  saved scans and the log too, and keeps them unless you say yes. If you installed it for all
  users, that question is only about the account that uninstalls it.
- **macOS:** open "Uninstall drabscan" in Applications. It asks the same. If you dragged
  an older drabscan into Applications yourself, move it to the Trash instead.
- **Linux:** remove drabscan in your software app, or run `sudo apt remove drabscan`. The
  saved scans stay until you delete their folder.

If you built it yourself, delete the program and the `drabscan` folder you built it in. The
saved scans and the log are in the folder named under "Files it keeps", which you can delete. If
you used `--data` or set `DRABSCAN_DATA`, delete the `.drabscan` files, `drabscan.log` and
`drabscan.old.log` in that folder too. Your own files are not affected by any of this.

Rust and Git are separate programs. Remove them only if nothing else needs them.

The window's look and the icon are called Sounding, as in measuring depth. The typefaces are Inter, Big Shoulders Display and IBM Plex Mono, each under the SIL
Open Font License. Their licences are in `window/assets/fonts`.

## Good to know

- Sizes are in decimal units: 1 TB is 1,000,000,000,000 bytes. Windows Explorer
  calls 1,099,511,627,776 bytes 1 TB, so its numbers look smaller.
- On this computer's drives a file counts for the room it takes. One that is kept
  online only by OneDrive or iCloud counts as 0, and a compressed or partly empty
  one for what is really stored. `size:` in Find goes by the same number. The full
  length is in the preview, and "Not scanned" says how much the total leaves out.
- A file with several names (hard links) counts once, under the first of its names
  in the alphabet. So deleting that one alone may free nothing.
- On a network drive every file counts at its full length, because not every server
  answers truthfully about the rest.
- Links are not followed, so nothing is counted twice through them.
- Files that OneDrive or iCloud keep online only are listed, but never opened,
  because opening one would download it.
- drabscan works from a normal account and sees what that account can see.
- If a network share is not connected, or a folder that had files is suddenly
  empty, drabscan keeps the last good scan. `--replace` overrules that.
- A folder you scan by itself counts with its newest scan, also in reports about
  the folder around it. If the folder around it was scanned while that drive was
  not connected, both count and the report says so. If the same place is now
  connected under another name or address, only the newer scan counts and the
  report says that too.

## Known limits

- When a folder inside an older scan is scanned again by itself, a file with a name in
  that folder and another name outside it counts twice. Scanning the outer folder again
  puts that right. A single folder's size leaves out files counted under a name elsewhere.
- Copies that share their contents on the disk, as a Mac makes them, count in full
  for each. So do Windows' own files where Windows keeps them compressed.
- A file type goes by the name, so a TypeScript file, which ends in `.ts` as a video stream
  does, counts as Video. Codec looks inside the file.
- Rare codecs show up as `Unlisted codec "xxxx"` or "codec not recognized". They
  still count in every total.
- A file whose content changes while its size and date stay the same keeps its
  old codec. `drabscan scan --recheck` opens every media file again.
- A scan stopped while it is still listing files starts over next time.
- If a network drive hangs, the scan waits for as long as your system does.
- On macOS, search can miss accented names that the disk stores in a split form.

## Test it

`cargo test` runs the tests. On Windows, `scripts/test.ps1` runs everything, in
Windows PowerShell 5.1 or PowerShell 7. The sample media files are generated test
patterns, made by `scripts/make-samples.sh`.

## License

MIT. See [LICENSE](LICENSE).
