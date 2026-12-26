# Handoff

## 1.3.0, the player, file changes, codec details, duplicates and file types (2026-12-26)

On 2026-12-26 the owner asked for a release to download from GitHub. Branch
`claude/project-thread-07g53l`, made from `claude/drabscan-release` at 4a1be4f. It only raises the
version number to 1.3.0 and corrects this file: the program is what was merged in pull requests 4 to 8,
each reviewed by a fresh session. Those five parts are the next five sections.

Not tried by hand, by anyone: any of the five on a real Windows PC, Mac or network share. The release
notes say so. This is the first version that the update check of 1.2.0 can offer.

Release steps are the ones under 1.0.0.

## In 1.3.0: space by file type (2026-12-25)

Branch `claude/project-thread-fa5cvm`, made from `claude/drabscan-release` at fe150b6. The version
number is unchanged. A fresh session reviewed 85c480f and passed it with nothing that blocks a merge.
After that the duplicate finder was merged into the branch, with no change to either beyond the number
of tabs, and all of GitHub's tests passed on 7372c36. Merged into `claude/drabscan-release` as pull
request 8 on 2026-12-26, after the owner's yes. No release was asked for.

The codec breakdown has one row for everything that is not video or sound. This adds a fourth
breakdown for all files, from the names in the saved scans. No scan is needed and no file is read.

- **`src/kinds.rs`** has the types and their endings. The kind buttons of Find now use the same list,
  which gained some endings, such as `3gp`, `orf` and `pkg`. An ending that is in no type has a row of
  its own (`.vmdk files`), so nothing large hides in "Other". No ending, one over 16 letters, or one
  with spaces or signs in it goes to "Other: no file type".
- **`report::by_type`**, `drabscan report --by type`, and `by_type` in `--json`. A plain
  `drabscan report` shows the new table too.
- **"File type"** in the window. A click lists the files of a row, and a button in Find lets the type go
  again. `type:pictures` does the same as typed words.

| Done check | Result | Evidence |
| --- | --- | --- |
| The rows add up to the same total as the other breakdowns | Pass | `types_add_up_to_the_total_across_scans`, `a_report_as_json_has_the_same_numbers_in_full` |
| A click on a row lists exactly its files | Pass | `searching_for_a_type_finds_exactly_the_files_of_its_row`, `a_type_row_leads_to_its_files_and_can_be_let_go` |
| The terminal and `--json` give the same numbers | Pass | `space_by_type_is_the_same_in_words_in_json_and_in_a_search` |

Worth a close look in the review:

- `Filter::types` and `by_type` must agree on every name. Both go through `kinds::ending` and
  `kinds::of_ending`. The older `ext:` filter has a rule of its own: it takes `.jpg`, a name with
  nothing before the dot, for a picture, and the breakdown does not.
- `filters.txt`: a saved filter with a type has 13 cells. 1.2.0 and older pass over such a line, and
  lose it if they then save filters of their own.
- The window lists 500 types and sums the rest (`TYPES` in `window/src/app.rs`), as the list is laid
  out for each picture. The export and `--limit 0` have all.

Known: `.ts` counts as Video, also for TypeScript. Endings that a program numbers, such as `.001`, each
get a row. The review named four small things, left as they are: the `.jpg` rule above; "Other: no file
type" shows with 0 files when there are none; `type:folder type:video` finds nothing and gives no hint
why; and a terminal cannot list the files of the "no file type" row.

On one Linux machine, with a million made-up files, `report --by type` took 0.08 s in all and `find
type:video` 0.3 s, no slower than `ext:mov`.

Not tried: a real drive, and anything by hand.

## In 1.3.0: the list of duplicates (2026-12-25)

Branch `claude/project-thread-1rb4n3`, made from `claude/drabscan-release` at fe150b6. The version
number is unchanged. A fresh session reviewed a3ef529 and passed it with nothing to change. Merged into
`claude/drabscan-release` as pull request 7 (5ea4a7d) on 2026-12-25, after the owner's yes. No release
was asked for.

The owner asked for photo cleanup and OK'd step one only, a view that **lists** exact duplicates, and
then asked for "duplicates of everything". It moves, renames and deletes nothing. Not approved to
start: moving extras with a preview and undo, look-alikes, junk and screenshots. All code is new, and
the owner's own script was not used.

- **`src/duplicates.rs`** takes the files of the saved scans, keeps those that share their length with
  another, reads the first 64 KB of each, several at once, and then the whole of those that are still
  alike, one at a time. Equal means equal length and SHA-256 (the `sha2` library, new, MIT or
  Apache-2.0).
- **`drabscan duplicates [path]`**, with `--photos` for photos only, also with `--json`.
- **"Duplicates"** in the window (`window/src/duplicatesview.rs`), with "Photos only", Stop and an
  export. The screen shows the first 5,000 sets, and the export has all.

Worth a close look in the review:

- `may_read`: a file on a network drive is read only below a folder that was picked on that same drive.
  In a terminal, naming it picks it. In the window it takes a tick and then the button. The drives are
  asked about again before each file. The answer for a folder is kept while files of that folder follow
  each other and no drive changes. `scripts/check-network-linux.sh` checks it with real sshfs shares.
- `Reader::read`: that files are opened only for reading, that a link is not followed, and that a file
  kept online only is not opened.
- `id` on Windows, the only new unsafe code. It tells hard links apart from copies.

On one Linux machine, 100,000 made-up small files took 0.3 s, and two equal files of 4 GB 5.5 s, all
of it still in memory. No real disk or share has been timed.

Known limits:

- One share scanned under two addresses can show each file as a copy of itself, as the two cannot
  always be told to be one. This only makes the list wrong now, but **a later step that moves extras has
  to rule it out first**.
- A scan of a whole drive lists the copies that the system and programs keep on purpose. The window and
  the README say to leave those alone. **A later step that moves extras must not offer them.**
- A Mac's copies that share their contents on the disk are listed, though deleting one frees little.

The review named two things to tighten **before a later step moves files**:

- `Reader::read` looks for a link and then opens by name. Opening without following links and checking
  the opened file closes the gap between the two.
- Two files count as names of one file when their number, length and first 64 KB match. A server that
  repeats numbers could hide a real copy that way. Asking for a link count above 1 as well rules it out.

Not tried: a real drive or photo library, a real network share on Windows or a Mac, a real online-only
file, and anything by hand. The engine's Windows and Mac parts were linted from Linux. GitHub's machines
run the tests.

## In 1.3.0: codec details and preview (2026-12-24)

Branch `claude/project-thread-jzo88f`, made from `claude/drabscan-release` after 1.2.0. The version
number is unchanged. The player and the file changes are merged into this branch. On 2026-12-24 the owner
chose: a fresh session rechecks this branch, and if it passes, it is merged into
`claude/drabscan-release`. No release was asked for.

The owner asked for "a video codec reader and preview". Codec names, and still pictures on Windows,
were there already. New:

- **What a file says about itself** (`src/media/details.rs`, and a `details` function beside `probe` in
  each container's file): profile, size, frame rate, scan type, bit depth, chroma, colour and HDR,
  duration, timecode, sound tracks. Read for the chosen file only. Scans, their speed and the saved
  layout are unchanged. `src/media/bits.rs` reads the setup data of H.264, HEVC, AV1 and MPEG-2.
- **`drabscan info <files>`**, also with `--json`.
- **The preview** lists the same lines, and has a picture on more systems: Quick Look on a Mac (thumbnails
  in the list too), and otherwise one frame from FFmpeg where the person has installed it
  (`window/src/still.rs`). FFmpeg is not bundled: it would add far more than drabscan's own size, and
  its licence is LGPL or GPL. `window/src/ffmpeg.rs` is the player's, unchanged.

Worth a close look in the review:

- That a network drive is still read only after a click: `fetch` in `window/src/art.rs`, for `Details` and
  `Picture`. Its test covers both. FFmpeg is not even looked for when the file may not be read.
- What FFmpeg is told: only the file protocol, a list of formats without playlists, a limit on the
  picture size, 15 seconds, and a limit on how much of its answer is read.
- The Quick Look block in `art.rs`. On GitHub's Apple silicon Mac it drew a video; on its Intel Mac it
  answered with nothing, and did not hang. Why is not known. The `.pkg` is built on that Intel Mac.
- Damaged files: 2.1 million altered samples gave no panic, and the slowest took under 1 ms. That was a
  one-time run in release mode with overflow checks; a shorter version is in `tests/details.rs`.

A fresh session reviewed e3dcbf6 and passed it with small fixes advised. Fixed since: a long box header
past the end of its parent wrapped a number (harmless in a release build), a stuck FFmpeg was waited for
twice, and a link to an FFmpeg on a share was followed. Two more faults came up when the branches were put
together, and each has a test that fails without its fix. The buttons under the preview moved up when the
details arrived, so that a click on "Play" could miss. And after a rename or move, another file that took
the same name showed the details and picture of the first (`Art::forget_files`).

Not tried: a real camera file of any make, anything by hand on Windows or a Mac, and FFmpeg on a real
share. The samples come from FFmpeg's encoders. On 53 of them, 331 values were compared with ffprobe. All agree,
but for two things: ffprobe gives no rate for most files of one frame, and the duration of a stream
(`.ts`, `.m2ts`, `.vob`) is up to 0.1 seconds shorter here, as its last frame has a start and no end.

Known limits: interlaced H.264 is not called that unless the container says so, as the header only says
that it is possible. HEVC in a transport stream shows its codec and duration only. One file is read at a
time, so a slow picture holds up the next preview.

## In 1.3.0: changing files (2026-12-24)

Branch `claude/project-thread-janvh4`, made from `claude/drabscan-release` with 1.2.0 in it. The version
is still 1.2.0 and has to be raised before a release. Merged into `claude/drabscan-release` as pull
request 5 (fc3420e) on 2026-12-24, after two rechecks by a fresh session and the owner's yes.

The owner asked for file operations like those of Directory Opus. This is the cheap first version, in
drabscan's own design: rename, copy, move, and the Recycle Bin or Trash, for one or several items of the
list. It ends the promise that drabscan never changes files, so the README and the words at the bottom
of the window say what holds now.

- **`window/src/changes.rs`** has `check` (reads only, gives what the question shows) and `run`, which
  checks each item again just before it acts. The engine and the terminal program still change nothing.
- **`window/src/trash.rs`** hands items to the system's bin, one implementation for each system.
- **`window/src/changesview.rs`** is the question, the progress and the result.
- After a change the saved scans of local drives that hold it are refreshed (`App::refresh_again`).

Worth a close look in the review, as these can lose files:

- `rename_new`: it must never replace. Linux and Mac use the system's own exclusive rename. Drives that
  do not know it go through `rename_reserved`, which takes the name with an empty file or folder first.
- `copy_new`: deletes only the `.drabscan-copy-…` it has just made (`remove_own`). A `census` of the
  original before and after the copy finds work that was saved meanwhile, and each file is synced.
- Windows: `PreDeleteItem` stops a delete that would not go to the bin, and `FOF_WANTNUKEWARNING` has
  Windows ask about what is too big for it. The first has not met a drive without a bin, nor the second a
  file that is too big.
- `Care::holds_back` and `look`, for what must never be moved or deleted.
- Between the question and the act only a folder's own date is compared, not what lies deeper in it. A
  folder on the way to the bin or renamed takes that along, so nothing is lost.
- A folder that holds online-only files can go to the bin. Only a file chosen by itself is refused.

A fresh session reviewed 374e009 and found three faults: work saved deep in a folder during a move to
another drive was missing from the copy, a rename in a case-sensitive folder on Windows could replace
another file, and an original could be binned before its copy was on the drive. These, "deleted for
good" being told as binned, the log being written only at the end, and most of the smaller points are
fixed, each of the first five with a test.

The recheck of a8defdb confirmed those and found one more: on a drive that cannot rename without
replacing, an error while the old name was removed could take both names away (`drop_first_name`, now
with a test). It also found that errors on closing a copy were dropped on Linux, and that a Mac took any
sync error as a reason for the weaker sync (`on_the_drive`). Both are changed, without a test, as a
throwaway drive does not give those errors. A second recheck of
1f7cf6e passed. It advised one more guard of the same kind, for a drive without hard links as well
(`replace_reserved`), which is in with a test. The Mac runs on GitHub were green.

Another session found that choosing several items could leave the preview on one that was only passed
with the arrow keys, and read it from a network drive. The preview now goes by the item that was clicked
(`App::was_clicked`), with a test.

Known: on Linux a copy does not keep extended attributes. A sync for each file makes copies of very many
small files slow.

Not tried by hand, by anyone: any of it on a real Windows PC or Mac, a real network share, and a drive
without a Recycle Bin. Tests use throwaway files, and on Windows and a Mac one test puts a small made-up
file and folder in the real bin.

While a film plays, the keys and buttons for changing files are off. What a change that was still
running has to tell waits until the player is closed. On Windows a film that is playing may be held open
by FFmpeg: then its change fails and says so, and the file stays. Nobody has tried that.

Left for later: undo, a new-folder button, renaming many at once, two folders side by side, and drag
and drop.

## In 1.3.0: the player (branch `claude/drabscan-player`, merged 2026-12-24)

Made from `claude/drabscan-release` at 1.2.0. The owner asked for a video player in drabscan, on a
branch of its own. It was merged into `claude/drabscan-release` as pull request 4 (9dae834). No version set.
A fresh session reviewed 46e3fac and found six faults, the worst a freeze on a damaged film
whose complaints filled the pipe; all are fixed, and a recheck passed. The owner chose this way of playing, with the person's own FFmpeg, over only
opening the usual player and over shipping the decoders.

- **FFmpeg is the person's own**, found on the `PATH` and started as a separate program
  (`window/src/ffmpeg.rs`, which the preview branch may share, so keep it the same in both). Nothing of it
  is in drabscan, so the licence stays MIT and the installer small. Windows' own decoders were passed over
  because they do not list ProRes, DNxHR or MXF.
- **`film.rs`** asks `ffprobe` what is in a file, then reads plain pictures from one `ffmpeg` and sound
  from another. **`sound.rs`** hands the sound to the loudspeaker through the `cpal` library (Apache-2.0,
  new), and what was heard is the clock that the picture follows. **`player.rs`** draws it over the window.
- **"Open in your usual player"** works without FFmpeg (`open::in_player`). It takes a real file with a
  film or sound ending only, never a link or a folder. This is the first time drabscan opens a file.
- On Linux, building needs `libasound2-dev` and the `.deb` now depends on `libasound2`.

Tried on Linux only, with the real window on a virtual screen: H.264, ProRes in 4K and MPEG-2 in MXF with
two sound tracks played, the frame number shown was the one drawn into the picture, and flashes came
30 to 60 ms after their beeps, with the screen drawn by the processor. The Windows and Mac parts were
only linted from Linux, apart from what GitHub's machines test. Nobody has heard it on a real loudspeaker.

Worth a close look in the review:

- Files made to do harm: the list of formats and the `file` protocol in `ffmpeg.rs`, and that a playlist
  is refused (`a_list_of_other_files_is_refused` in `film.rs`).
- That only a press of "Play" reads a file, and that an online-only one is never read.
- That no `ffmpeg` is left running after the player closes (`put_down` in `film.rs`).
- Unplugging headphones while it plays, which nobody has tried.

## 1.2.0, the check for updates, released 2026-12-24

Branch `claude/project-thread-o4autb`, made from `claude/drabscan-release` after 1.1.0 was published.
Reviewed, released as `v1.2.0` and merged into `claude/drabscan-release`.

The owner asked for drabscan to check git for updates, offer them, and have a tick box that allows the
automatic check. What was built:

- **`window/src/update.rs`** asks `github.com/Drabsnarg/drabscan/releases/latest` where it points, with
  the system's own `curl`, and reads the version from that address. No page is fetched and no answer is
  parsed beyond three numbers. Drafts and pre-releases are never offered, as GitHub leaves them out.
- **"Updates" in the header** has "Check now" and the tick, which starts off and is kept in `view.txt`.
  With the tick, every opening asks once. A newer version is offered at the bottom of the window, with
  "Open the download page" and "Not now". A check that fails says so only under "Updates".
- **It does not download or install.** The downloads are unsigned, and a SHA-256 on the same release
  page proves nothing if that page is tampered with. Doing that safely needs signing first.
- On Linux the `.deb` now recommends `curl`. Without it the menu says that it is missing.
- The scan totals in the header are cut short in a narrow window instead of running under the buttons.

A fresh session reviewed 4f578db and found one fault, fixed since with a test: a second open window
wrote its own copy of all settings and could bring back a tick that was taken away. A window now saves
only what was changed in it (`Looks::with_changes`). That fix passed a recheck.

Known: the check does not follow a proxy that is set only in the Windows or Mac system settings, and it
stops working for installed copies, with a message, if the repository is ever renamed.

Worth a close look in the review:

- That nothing reaches the internet without the click or the tick (`App::check_updates` and who calls it).
- The whole question, in `question()`. Proxy settings in the environment are still followed.
- The Windows and Mac parts (`curl.exe` by full path without a terminal window, opening the page with
  Explorer or `open`) were linted from Linux and have not been tried by hand.
- README: "Get it" and "What it will not do" say what the check does.

Release steps are the ones under 1.0.0. The first update that anyone is offered is the one after 1.2.0,
since 1.1.0 cannot check.

## 1.1.0, released 2026-12-24

Branch `claude/project-thread-g0k1xk`, made from the released 1.0.0.

What changed since 1.0.0:

- **Refresh on open.** The window shows the saved scans at once and rescans the ones on this computer's
  own drives in the background (`job::refreshable`, `Request::refresh`, `Refresh` in
  `window/src/app.rs`). A network drive is refused in three places: the list of what to refresh, the
  path as typed, and the path once links are followed. A scan the person asks for goes first. A tick
  under Drives turns it off. Every scanned drive also has its own Refresh button.
- **Free space** for each local drive, in the window and in `drabscan drives` (`Volumes::room`). A
  network drive is not asked, so its free space is not shown.
- **Search:** `a|b`, `date:` with one date or two, "Changed from" and "to" under Advanced, and keys
  (`App::keys` in `window/src/browse.rs`). The preview waits a third of a second after a key.
- **`--json`** for `drives`, `report`, `archive`, `find` and `unread` (`src/answers.rs`, `src/json.rs`).
  Network drives nobody picked are counted and not named, except by `drives`.
- **Codec** is the last column of a saved list.
- **A new icon and look, "Sounding"**, from the owner's brand kit. `window/src/icon.rs` has three
  drawings for small, medium and large sizes, and `window/src/theme.rs` the colours. The kit's stencil
  typeface for tabs is not used: it is hard to read at the size of a tab.
- The tagline is under the title of the README and in the window before the first scan. The line "Here
  be large files." is under Free up space.

A fresh session reviewed ca1f0ba and found five faults, all fixed with a test each: a share scanned
through a local link was read by the local drive's Refresh button; Stop left a waiting scan in line; the
arrow keys opened files on a share for the preview; a refresh with a disk unplugged dropped that disk's
files; and a search typed during a reload kept old results. Links are now followed by name, so that a
refresh does not even ask a share whether a path exists (`Volumes::leads_to_network`). The recheck found
that a share mounted over a folder scanned earlier was still read for previews and thumbnails, in 1.0.0
too. The thread that reads files now asks the system which drives are network drives before each one
(`fetch` in `window/src/art.rs`), and only a clicked file passes.

Worth a close look in the review:

- That nothing can reach a network drive without a click. `tests/engine.rs` and the Linux script
  cover the engine; the window is covered by `window/tests/window.rs` with a pretend share.
- The three system calls for free space, above all `GetDiskFreeSpaceExW` on an empty card reader.
- `looks_like_another_disk` in `src/job.rs` is a guess: it stops a refresh only when nothing from the
  top of the old scan is there any more. Two disks that share a folder name get past it.
- While a refresh runs, the old scan, the one being made and the one on screen are all in memory. The
  same was true of a rescan before, but now it happens at each opening.

Not measured or tried: how long a refresh of a large real drive takes, and anything by hand on a real
PC, Mac or share.

Left for later on purpose: the MCP server (waits for the owner's trial) and live updates while the
window is open (1.2).

Release steps are the ones under 1.0.0.

## 1.0.0, released 2026-12-24

Branch `claude/project-thread-9xscl9`, made from 0.4.2.

What changed since 0.4.2:

- **Sizes are the room files take on the disk** (`src/room.rs`, `Files::take_less`, `Index::length`).
  Online-only files count as 0, sparse and compressed ones for what is stored, and a file with several
  hard links once, under the first of its paths in the alphabet. `Files::size` holds that number, so
  every total, sort and `size:` filter goes by it; the full length is kept only for files where it
  differs. Network drives still count full lengths, on purpose: some servers report 0 blocks.
- **Saved scans have a new layout (5).** Layout 4 still opens, so codecs are reused, and the report and
  the window ask for a new scan. 0.4.2 cannot open a layout 5 scan.
- **Apps view:** Windows' own programs are started by full path, and the confirm list shows the command.
- **Mac:** a `.pkg` with a welcome page and the licence instead of the disk image, and "Uninstall
  drabscan" beside the app, which can delete the saved scans.
- **Linux:** a `.deb` for Ubuntu 22.04, Debian 12 and later. It has no licence page: a `.deb` cannot show
  one without asking questions in a terminal.
- The README points to the Releases page and has one section about the window.

Worth a close look in the review:

- `src/room.rs` on Windows: the unsafe directory read, and that nothing in it can recall an online file.
- A local scan on Windows now lists each folder twice, once for the file numbers, and holds about 24
  bytes a file for them until the listing ends. Neither cost has been measured on a large drive.
- `installer/mac/uninstall.sh` runs as root and removes three fixed paths.
- Reading one folder of a scan can show less than the folder holds, when a hard link in it is counted
  under a name elsewhere. Scanning a folder inside an older scan again can count such a file twice.

A fresh session reviewed c03d0c5 on 2026-12-24 and found no safety problem on Windows or Linux. Its one
medium point was that the Mac package would have changed the owner of `/usr/local/bin`; the command is now
inside the app, linked by `installer/mac/scripts/postinstall`, and the package test compares owners. A
program that an uninstall command names without its folder is run only if it is Windows' own.

Not tried by hand, by anyone:

- 1.0.0 on a real Windows PC or Mac. GitHub's machines install, start and remove it.
- "Uninstall drabscan" by its own window. The script it runs is tested; the questions it asks are not.
- Moving an app to the Trash on a Mac; on Windows an uninstaller that asks for an administrator, and
  removing a Store app.
- A real OneDrive or iCloud online-only file, and a real network share since 0.3.1.
- WinDirStat beside it. Until then, no speed claims.

Release steps, after the yes: tag the reviewed commit `v1.0.0`, attach the three files from the "Windows
setup", "Mac app" and "Linux package" runs of that commit with their SHA-256, and publish it as a full
release. Then make that code the default branch.

# Earlier work, oldest first

Release 1, the media report. Written 2026-12-22.

## Done

A command line program with six commands: `drives`, `scan`, `report`, `archive`,
`find` and `unread`. All of it is new code. Every sample and example is made up.

| Done check from the plan | Answer | How it was checked |
| --- | --- | --- |
| Local folder and network share, normal account, on all three systems | Linux yes | Real sshfs shares, scanned from an account without admin rights. On Windows and macOS only local folders have been scanned, by the tests |
| A connected share that was not picked is listed and not read | Linux yes | `scripts/check-network-linux.sh` records every file call, also for a share connected while a scan runs. In Wine, a network drive letter is listed as "not scanned" |
| A local scan skips a share mounted inside it | Linux yes | Same script, plus a test that runs on every system with a pretend mount |
| Picking one share scans that one only | Linux yes | Same script |
| File count and bytes match the system's count | Linux yes | 77,236 files, equal to `find`. `scripts/test.ps1` does the same on Windows |
| ProRes, DNxHR, H.264 and HEVC are named correctly | Yes | `tests/codecs.rs`, and MediaInfo agrees on eight ProRes, DNx and MPEG-2 samples |
| Each breakdown adds up to the full size, with an "other" row | Yes | `tests/scan.rs` |
| Every unreadable folder is listed | Linux yes | `tests/scan.rs` and `tests/cli.rs`. They need a non-root account |
| A million files: archive question and search under 1 second | Yes | 0.08 s and 0.11 s including startup; 0.41 s for `*.txt`. See `examples/made_up_index.rs` |
| When 1% of the media changes, only those files are opened | Yes | `tests/scan.rs` |
| Timed beside WinDirStat on one share and machine | **No** | Needs a Windows PC |
| Tests pass on macOS, Linux, and Windows in both PowerShells | See Actions | `.github/workflows/ci.yml` runs them on GitHub's machines at every push |
| README says Claude Code, license is MIT | Yes | |
| Everything is made up, nothing from a workplace | Yes | Samples come from `scripts/make-samples.sh` |
| Separate review passed, and publishing approved | **No** | Next step |

## The window (release 2, first half), 2026-12-22

`window/` is a second program, `drabscan-window`, built on the same engine. The
scan rules moved from the command line into `src/job.rs`, so both follow them.
New in the engine: `map.rs` (the ring), `export.rs` (lists that never replace a
file) and Cancel. The window never changes files: a right-click offers only open
folder, copy and export, and a file is shown in its folder, never opened.

| Done check from the plan review | Result | Evidence |
| --- | --- | --- |
| Opens from an icon, with no terminal | Not proven | The release program opened on Windows with its window titled drabscan. Nobody has double-clicked it, and there is no shortcut until the installer |
| Pick a folder or tick a drive, see progress and Cancel | Not proven by hand | Cancel is tested in `tests/engine.rs`. The system's folder picker and the progress line have not been seen on screen |
| Unticked network drives never read, all three systems | Not proven for the window | Same engine as the command line, which the Linux script checks. No real share on Windows or a Mac yet |
| Ring goes in and back on a click, name and size on hover | Pass for clicks, hover not proven | `window/tests/window.rs` |
| View by codec, project and age | Pass | Same tests and pictures |
| Million files: open under 3 s, search under 0.2 s, under 200 MB | **Fail on memory** | Made-up index, release build: loads in about 0.6 s and searches in under 0.1 s (test harness, warm disk). Memory 201 MB working set, 233 MB peak |
| Find the biggest project and a named file in under a minute, unaided | Not proven | Needs the owner |
| Own name, icon and look | Pass | `window/src/icon.rs` |
| README credit, MIT, made-up pictures only | Pass | |
| Fresh reviewer passed it, the owner said yes to release | No | |
| Tests in PowerShell 5.1 and 7 | Pass on this PC | `scripts/test.ps1` |
| macOS and Linux builds of the window | Not proven | CI was changed to cover it and has not run, as nothing was pushed |

Known limits: with hundreds of folders of a like size the first ring shows the
120 largest as thin slivers and sums the rest. Memory could come down by reading
the saved index in pieces instead of whole. The installers must carry the
licence notices of the libraries and of the fonts built into the window.

Next: a review by a fresh session.

**Windows installer (branch `claude/drabscan-installer`):** `scripts/build-installer.ps1` builds
`dist/drabscan-setup-<version>.exe` with Inno Setup 7.1.1. `scripts/test-installer.ps1` installs a
test copy, runs it and uninstalls it, and passed in PowerShell 5.1 and 7 on one Windows PC. It is not
signed. Not tried by hand: the setup screens, the delete-my-scans question and an all-users install.
The test is not part of `scripts/test.ps1` or CI, since it needs Inno Setup.

**App check, first version (branch `claude/drabscan-apps`):** `scripts/check-apps.ps1` reports
installed apps, startup entries and desktop items, and changes nothing. `scripts/test-apps.ps1`
(run by `scripts/test.ps1`) passes in PowerShell 5.1 and 7 on made-up data. Not reviewed. A launch
date is left blank when apps share an install folder. Services and scheduled tasks are not listed.
Store app sizes are not read. It is a script, not yet a `drabscan` subcommand.

## Choices that differ from the plan

- **Codecs are read by our own code, not the MediaInfo library.** This keeps the
  program one small file per system with nothing to install beside it. The cost
  is coverage: MediaInfo knows more rare formats. Those show up as `Unlisted
  codec "xxxx"` or "codec not recognized" and still count in every total.

## Review

A separate review of the first version found 13 points, four of them serious. All
are fixed, each with a test: shares connected during a scan, projects named
"Other", unmounted shares replacing a good scan, newer scans of a folder inside an
older one, Windows names that end in a dot, indexes from a newer version, missing
formats (FLV, W64, raw DV, H.264 in VOB), and smaller ones.

## Next

1. The reviewer rechecks the fixes.
2. On a Windows PC: scan a share, then time drabscan and WinDirStat on that share,
   each twice, and write down both second runs. Until then no speed claims.
3. On a Mac: `drives` with a share connected, then a scan of `/`, which should
   skip the share and count `/Users` once.
4. A `main` branch for reviewed work. The first branch pushed became the default.
5. Release 2 brings the installers. Each needs a real uninstaller that removes the
   program and offers to remove the saved scans and the log.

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

## Planned: batch uninstall (not started)

A button in the window opens a list of installed apps, where several can be ticked and uninstalled
in one batch. This is the one exception to the rule that the window changes nothing. Proposed, not
yet decided: confirm the ticked list first, run each app's own uninstaller, and log what worked and
what failed. Tests use made-up apps and never uninstall a real one.

## Window rework and 0.2.0 (branch `claude/drabscan-rework`)

Views, clickable breakdown rows, visible Find filters with saved sets, a batch uninstaller in the
Apps view, and a setup that upgrades in place. `scripts/test.ps1` and `scripts/test-installer.ps1`
passed in PowerShell 5.1 and 7 on one Windows PC. Uninstalling was only ever run on made-up registry
entries. A second Claude session reviewed the first commit and reported nine problems, which were
then fixed; the fixes have not been reviewed again.

Not tried by hand: a real uninstall (including one that asks for an administrator), removing a Store
app, the setup screens. Not done: searching inside files, regular expressions, thumbnails and
preview. macOS and Linux builds have not been run.

## 0.3.0 (branch `claude/drabscan-brand`)

Find lists everything when nothing is asked, any mix of kinds, codecs, dates and places can be
chosen, the less used filters sit behind Advanced, and the list shows as details, tiles or icons with
system icons, thumbnails and a preview. The Apps view keeps a History. The window wears the
Drabsnarg colours, mark and typefaces, with a new scanning bar. A saved list is named for its
drives and the time. Archive is now "Free up space" and Left out is "Not scanned".

`scripts/test.ps1` and `scripts/test-installer.ps1` passed in PowerShell 5.1 and 7 on one Windows PC.
A million-file search was not re-run for memory; listing 2.75 million made-up files in order took
under 0.2 s. A second Claude session reviewed it; its findings on folder sizes across scans, icons
on network drives, stale lists, A to Z order, nested places and icon edges were fixed, and the fixes
were not reviewed again.

Not tried by hand: a real network drive, the setup screens, the window on a second screen size or
scaling, macOS and Linux. Known: one very slow drive can delay thumbnails and previews of other
files; exporting a whole large drive holds the list in memory while it is written.

## 0.3.1 (branch `claude/drabscan-release`)

Two failures from the pre-publish check were fixed. An app whose registry entry changed after it was
listed is no longer run, and only a well-formed product code is handed to Windows Installer. The
confirm list names each publisher. The installer build keeps this computer's folders out of the
programs and fails if one is found (`scripts/check-built-paths.ps1`). A network drive is now read
4 at a time instead of 8.

`scripts/test.ps1` and `scripts/test-installer.ps1` passed in PowerShell 5.1 and 7, and fmt and
clippy were clean. Not reviewed by a second session yet. Not tried: a real network drive.

## 0.4.0

"Up a level" in the list and the ring, "This folder only" and "Show files" in the list, a slice for
every scanned place, a Mac disk image (`scripts/build-mac.sh`, run by the "Mac app" workflow) and Mac
uninstall that moves apps to the Trash. The two odd uninstall commands noted under 0.3.1 are now read
correctly. A second Claude session read the code and found no serious problem.

Not tried: anything on a real Mac, and a real network share for the ring change.

## Mac icons (after 0.4.0)

First try on a real Mac: most files and the apps had no icon, because icons were only ever fetched
on Windows. The Mac now asks AppKit for them, and apps show their own in Find and in the Apps view.
Type-checked and linted for `x86_64-apple-darwin` from Windows, and `scripts/test.ps1` passed in
PowerShell 5.1 and 7. The test that draws real icons runs only on a Mac and has not run yet. Not
reviewed by a second session. No thumbnails on a Mac yet. App removal on a Mac is still not tried.

## 0.4.1

The version that carries the Mac icon change above. The README now says the Mac download has had a short
first try on a real Mac. The icon change has not been looked at on a real Mac.

## Mac online-only files (branch `claude/drabscan-icloud`, after 0.4.1)

The window on a Mac now checks the same flag as the scan (`SF_DATALESS`) before it reads a file for the
text preview or asks for a file's own icon, so an iCloud-only file should no longer be downloaded by
looking at it. `scripts/test.ps1` passed in PowerShell 5.1 and 7, and clippy was clean for Windows and
`x86_64-apple-darwin`. The Mac-only test has not run, the download itself has not been tried on a Mac,
and no second session has reviewed it. Not pushed.

## 0.4.2

A second Claude session reviewed the Mac online-only change and passed it: the window reads file
contents only for the text preview and a file's own icon, and both now check the flag first. It has
still not met a real iCloud file. One small case remains untried: an app whose own icon file is
online only, while the app's folder is not, might download that file.

The Windows setup is now built and install-tested on GitHub by the "Windows setup" workflow.
