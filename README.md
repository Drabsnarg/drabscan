# drabscan

Drabscan is a file scanner that shows drive status in a visually intuitive and
easily navigable way, including NAS drives if selected, alongside a file index
that can help manage those files.

> **Not here yet:** an installer for Linux, so there you build it yourself. The
> Mac download is new and has had only a short first try on a real Mac.

It shows what is using your disk space by codec, project and age, on Windows,
macOS and Linux. It is made with video projects on a NAS or network share in mind.

It was built with [Claude Code](https://claude.com/claude-code).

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

## Get it

For a Mac there is a disk image, `drabscan-<version>-mac.dmg`, made by the "Mac
app" run under this repository's Actions tab. It holds the app and the terminal
command for both Intel and Apple silicon, so nothing else needs installing. Open
it and drag the drabscan app, not the `drabscan` command beside it, to
Applications. It is not signed with a paid certificate, so the first
time macOS blocks it: open System Settings > Privacy & Security and choose Open
Anyway. To let drabscan read every folder, add it there under Full Disk Access.

To build it yourself instead:

You need [Rust](https://rust-lang.org/tools/install) 1.95 or later and
[Git](https://git-scm.com). On Windows, the Rust installer also offers the
Microsoft build tools it needs. The same three commands work on all systems:

```
git clone https://github.com/Drabsnarg/drabscan
cd drabscan
cargo build --release
```

That makes two programs in `target/release`, each a single file that needs no
administrator rights (on Windows their names end in `.exe`):

- `drabscan-window` is the window.
- `drabscan` is the same thing for a terminal.

## The window

Open `drabscan-window`. Tick a drive and choose "Scan ticked drives", or choose
"Scan a folder…". A network drive is read only if you tick it or pick a folder
on it, and a scan can be cancelled.

- **The ring** is your folders, largest first. Click a slice to go into it, and
  "Up a level" or the middle to go back. Point at a slice to see its name and
  size. Among several scanned drives each has a slice wide enough to click, so a
  small network share shows a little larger than to scale.
- **Find** searches names as you type.
- **Codec, Project and Age** are the three breakdowns.
- **Free up space** suggests which projects to move away to free the space you name.
- **Not scanned** lists what was not read.

Right-click a line or a slice to open its folder, copy its path or save the list
for a spreadsheet. The ring, the lists and the search change, move and delete
nothing, and saving a list never replaces a file that is already there. The Apps
view is different: it removes the apps you tick and confirm.

## In a terminal

The `drabscan` program only runs in a terminal, so double-clicking it flashes a
window and no more. Open a
terminal in the folder that holds the program:

- **Windows:** in File Explorer, right-click the folder, choose "Open in
  Terminal", and type `.\drabscan drives`.
- **macOS and Linux:** open Terminal, `cd` to the folder, and type
  `./drabscan drives`.

Then scan something and ask about it:

```
drabscan drives                      list drives, and which have been scanned
drabscan scan D:\Projects            scan a folder, a drive or a share
drabscan report                      space by codec, project and age
drabscan archive 10TB                what to archive to free 10 TB
drabscan find "harbor interview"     find files and folders by name
drabscan unread                      folders that could not be read
```

`drabscan help scan` shows the options of a command, here of `scan`.

The program is not signed. If you copy it to another computer, Windows may say
"Windows protected your PC", and macOS may say it could not verify the program.
That only means nobody has paid to vouch for it. Run it if you built it yourself
or trust whoever did.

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

## The window

`drabscan-window` has four views: Folders (the ring), Files (lists and search), Split (both) and
Apps. Click a codec, project or age row to list its files.

Find lists every file and folder until you narrow it. The kind buttons can be pressed together,
such as Video and Folders. Advanced holds the rest: codecs, dates and drives (any number of each),
type, size, and matching by case, whole word or folder name. A set of filters can be saved under a
name. You can also type `ext:mov,mxf`, `size:>1GB`, `age:>6m`, `codec:prores`, `in:name` or
`-word`. In the terminal, put `--` before a `-word`.

The list can be shown as details, tiles or icons, in three densities, with a preview of the chosen
item. The icons are the system's own on Windows and macOS, and so are the thumbnails on Windows. A preview or thumbnail reads the
file, and nothing is ever run or changed. Files kept online only are left alone, and on a network
drive only the file you choose is read.

A folder can be listed with everything in its subfolders, or "This folder only", and with or
without the files. "Up a level" lists the folder around it.

An exported list is named for its drives and the time, and says both at its top.

Free up space suggests which projects to move away to free the room you name. It moves nothing.
Not scanned lists what was left out.

On a Mac, the Apps view lists the apps in your Applications folders, apart from Apple's own.
Tick several and confirm, and Finder moves each to the Trash, where you can put it back.

The Apps view on Windows lists installed apps. Tick several, confirm, and each one's own uninstaller
runs in turn. An entry that changed after it was listed is not run. What happened is shown at once, and History keeps it, from `uninstall.log` beside the
saved scans.

To update drabscan, run the newer setup over the installed one.

A network drive is read 4 folders or files at a time, and a local drive 8, to leave room for
others on the network. `drabscan scan --readers` changes that.

## Mac disk image

On a Mac with Rust, the Xcode command line tools and PowerShell 7, `bash scripts/build-mac.sh`
builds `dist/drabscan-<version>-mac.dmg`.

## Windows installer

With [Inno Setup](https://jrsoftware.org/isdl.php) installed, this builds
`dist\drabscan-setup-<version>.exe`:

```
powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1
```

It installs for you only, with no administrator prompt, adds drabscan to the Start menu, and
uninstalls from Settings > Apps. The installer is not signed, so Windows may show "Windows
protected your PC": choose More info, then Run anyway. `scripts\test-installer.ps1` installs a
test copy and removes it again.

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

- **Change the files it scans.** Scanning, searching and the reports only read. The
  one thing that removes anything is the Apps view: for the apps you tick and confirm,
  it runs their uninstallers on Windows, or moves them to the Trash on a Mac.
- **Scan a network drive by itself.** Network drives are listed as "not scanned"
  until you name one. A local scan skips any share mounted inside it and says so.
- **Hide gaps.** Folders it could not read, and drives it left out, are named
  below the totals.
- **Send anything anywhere.** Everything stays on your computer.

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
could not read. It contains folder names, so look it over before you share it. It
is never sent anywhere. At 1 MB it becomes `drabscan.old.log` and a new one
starts, so the two stay near 2 MB.

## Remove it

If you used the Windows installer, uninstall drabscan from Settings > Apps. It asks whether to
delete the saved scans and the log too, and keeps them unless you say yes.

If you built it yourself, drabscan adds only the program and one data folder to your computer,
so removing those two removes everything. Your own files are not affected.

1. Delete the program, and the `drabscan` folder you built it in.
2. Delete the data folder, which holds the saved scans and the log:
   - **Windows:** press Windows+R, enter `%LOCALAPPDATA%`, and delete the
     `drabscan` folder there.
   - **macOS:** in Finder choose Go > Go to Folder, enter
     `~/Library/Application Support`, and move the `drabscan` folder to the Trash.
   - **Linux:** open `~/.local/share` in your file manager and delete the
     `drabscan` folder. If you have set `XDG_DATA_HOME`, look there instead.
3. If you used `--data` or set `DRABSCAN_DATA`, delete the `.drabscan` files,
   `drabscan.log` and `drabscan.old.log` in that folder too.

Rust and Git are separate programs. Remove them only if nothing else needs them.

The window's typefaces are Inter, Big Shoulders Display and IBM Plex Mono, each under the SIL
Open Font License. Their licences are in `window/assets/fonts`.

## Good to know

- Sizes are the sizes of the files, in decimal units: 1 TB is 1,000,000,000,000
  bytes. Windows Explorer calls 1,099,511,627,776 bytes 1 TB, so its numbers look
  smaller. A file with several hard links counts once for each.
- Links are not followed, so nothing is counted twice through them.
- Files that OneDrive or iCloud keep online only are counted, but never opened,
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
