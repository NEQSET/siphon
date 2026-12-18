<div align="center">

<img src="assets/logo.svg" width="92" alt="Siphon logo: a bent tube and a drop">

# Siphon

**Download videos in bulk: a list of links, a playlist, or a whole YouTube channel.**<br>
Paste a channel link, tick the videos you want, and Siphon downloads them all.<br>
A small, quiet app for Windows. No ads, no account, no tracking.

[![Latest release](https://img.shields.io/github/v/release/NEQSET/siphon?label=release&color=c98b6b)](https://github.com/NEQSET/siphon/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/NEQSET/siphon/total?label=downloads&color=c98b6b)](https://github.com/NEQSET/siphon/releases)
[![Tests](https://github.com/NEQSET/siphon/actions/workflows/ci.yml/badge.svg)](https://github.com/NEQSET/siphon/actions/workflows/ci.yml)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-c98b6b)](LICENSE)

### [Download for Windows](https://github.com/NEQSET/siphon/releases/latest)

<img src="assets/screenshot-channel.png" width="49%" alt="The channel view: a channel's videos with thumbnails, lengths and view counts, some of them ticked"> <img src="assets/screenshot-batch.png" width="49%" alt="The download list in the middle of a batch: some videos done, three running, the rest waiting">

</div>

Siphon is a small window on top of [yt-dlp](https://github.com/yt-dlp/yt-dlp) and
[ffmpeg](https://ffmpeg.org), so it works with YouTube, Instagram, Dailymotion and the
[many other sites yt-dlp supports](https://github.com/yt-dlp/yt-dlp/blob/master/supportedsites.md).

## Three ways to download

### 1. A whole channel: tick and choose

Paste a YouTube channel link. Siphon lists everything on the channel, newest first:
videos, Shorts and past live streams, each with its thumbnail, title, length and view
count. Tick the ones you want, or press "select all", then "add videos". They join the
download list and Siphon works through them.

### 2. Many links at once

Copy a list of links from anywhere, one per line, and paste it. Every link joins the
download list at your default quality and format. Three download at the same time and
the rest wait their turn. A link that fails is marked and skipped; the others carry on.
A playlist link works too: Siphon asks first, then adds all of its videos.

### 3. One video, exactly as you want it

Paste a single link and Siphon shows what that video really offers: every resolution
from 360p to 8K, as MP4, MKV or WebM, or just the audio as MP3 or M4A, or only the
thumbnail. Pick, and download.

<div align="center">
<img src="assets/screenshot-main.png" width="620" alt="Siphon with a video's qualities and formats on show, and two downloads in the list">
</div>

Long lists are safe to leave running: a stopped or interrupted download continues where
it left off, unfinished downloads are remembered when the app is closed, and large
YouTube batches are slowed down just enough that YouTube does not block your connection.

## Install

1. Open the [latest release](https://github.com/NEQSET/siphon/releases/latest) and download
   the file that ends in `-setup.exe`.
2. Run it. Windows may say **"Windows protected your PC"**, because the installer is not
   signed with a paid certificate. Choose **More info**, then **Run anyway**.
3. Start Siphon. The first start downloads its helper programs (yt-dlp, ffmpeg and Deno,
   about 450 MB) from their official GitHub releases; the footer shows the progress.

Siphon needs Windows 10 or 11 (64-bit). It installs for the current user only and does
not ask for administrator rights.

Every release is built on GitHub's own machines from the code in this repository, by
[this workflow](.github/workflows/release.yml); no file built on anyone's own computer
is ever uploaded.

## Updates

Siphon looks for a new version of itself each time it starts. When there is one, an
update button with a dot appears next to the settings button:

<div align="center">
<img src="assets/screenshot-update.png" width="620" alt="The update question: the new version, what is new, and the buttons 'update now' and 'later'">
</div>

- **Nothing is installed until you press "update now"**, and never while a download is
  running. Downloads that are still waiting are kept and continue after the restart.
- Updating closes Siphon, installs the new version and opens it again. It takes a few
  seconds.
- The settings show the version you have and a "check for updates" button.
- Update files are signed. Siphon refuses a file that was not signed by this project's
  release key, or that was signed for a different version than the one announced.

The check is one request to GitHub for a small file
(`releases/latest/download/latest.json`). Nothing about you or your downloads is sent.

## Everything it does

- **Video from 360p to 8K as MP4, MKV or WebM.** Only the resolutions a video really
  has are offered.
- **Video is never re-encoded.** The best video and best audio for the chosen
  resolution are joined as they are. Only streams that already fit the chosen format
  are used; if a resolution can't be had in that format, the app says so and names
  the formats that work instead of switching quietly.
- **Audio as MP3 or M4A**, with the thumbnail embedded as cover art. (Sites don't
  serve MP3, so that one is converted; M4A keeps the site's own audio when it can.)
- **Thumbnails.** Optionally embed the thumbnail as a video file's cover, or download
  just the thumbnail as a JPG.
- **Title-only metadata.** Files carry the video's title and nothing else: no channel,
  date, description or chapters.
- **Whole YouTube channels, with a choice.** Paste a channel link and the app lists the
  channel's videos, Shorts and past live streams, newest first and 50 at a time, each
  with its thumbnail, title, length and view count. Tick the ones you want and they
  join the download list at your default quality and format.
- **Batches.** Paste several links, one per line, and they are queued at your default
  quality and format. Three download at a time; a link that fails is marked and skipped.
- **Playlists only when you say so.** A playlist link asks before adding its videos.
- **Stats for what you downloaded.** "save stats" writes the title, views, likes,
  number of comments, description and link of the finished downloads to a text file,
  a CSV file for Excel, or both. You tick which of these the file should hold.
- **Built for very long videos.** Free disk space is checked before starting, network
  drops are retried, and a stopped or interrupted download continues where it left off.
  Unfinished downloads are remembered when the app is closed.
- **Gentle on YouTube.** Large batches are slowed down so YouTube does not block
  your connection (see below).
- **Optional browser cookies** for videos that need a login. Off by default.

A note on Windows: File Explorer's Properties > Details shows resolution, frame rate
and length for MP4 files, but only the length for MKV and WebM. That is a limit of
Windows itself, not of the files, which play normally.

## Privacy

Siphon has no account, no analytics and no telemetry. It only talks to:

- the sites you download from, through yt-dlp;
- GitHub, to fetch and update its helper programs and to look for a new version of
  itself;
- YouTube's thumbnail server, for the pictures in the channel view.

## Channels

Channel download is for YouTube. Any form of channel link works (`youtube.com/@name`,
`/channel/UC…`, `/c/…`, `/user/…`). An old-style address without any of these
(`youtube.com/Name`) works too, but is slower to open: it is first read in full like
any other link.

- The view has three tabs, as YouTube does: **videos**, **shorts** and **live** (past
  live streams, which YouTube keeps apart from ordinary videos).
- "select all" ticks everything loaded on the current tab except videos that are for
  channel members only and videos that are already in the download list. Both are
  marked, and can still be ticked by hand.
- Streams that are live right now or have not started cannot be ticked.
- YouTube's list gives no length for Shorts and only a rough age for videos
  ("3 weeks ago"); view counts in the list are rounded.
- The channel view reads its lists without your browser cookies, even when they are
  switched on. (An old-style address is read once like any other link, with your
  cookies if they are on, before it opens as a channel.)

## Stats files

A stats file covers **every finished download showing in the list** at the moment you
press "save stats". One video downloaded twice (say as MP4 and MP3) appears once.

**You choose what goes into the file.** The question that "save stats" asks has a tick
box for each thing a file can hold: title, views, likes, comments, description, link,
upload date, channel, site, file names, and "time read" (when Siphon read the numbers).
Only what is ticked is written: a CSV file gets just those columns, a text file just
those lines. "all" and "none" tick or clear every box at once. The boxes stay as you
left them, also after the app is closed and whether or not you saved a file, so the
choice is made once and not for every batch. It is kept with the settings. Only boxes
left with nothing ticked are not kept: there would be no file to save, so the choice
you had before comes back.

- After saving, "remove these from the list" clears exactly the downloads that went
  into the file, so the next batch starts clean. "clear finished" does the same for
  everything finished.
- Finished downloads stay in the list until you clear it or close the app. If the app
  is closed while part of a batch is still unfinished, the finished ones come back
  together with the rest, so the stats file can still cover the whole batch. If
  everything had finished, the list starts empty and stats that were not saved are gone.
- The numbers are as they were when Siphon read each link, just before downloading.
  Each video shows that time as "Numbers as of" (the "time read" box). In a file
  without views, likes or comments the same line is called "Details as of".

What the sites give:

| | YouTube | Instagram |
| --- | --- | --- |
| Views | exact | not public |
| Likes | exact | exact, unless hidden |
| Comments | exact up to 999, then rounded by YouTube | exact |
| Shares, saves | not public | not public |
| Title | the video's title | the first line of the caption (Instagram has no titles) |

The **text file** prints "about 5,200" for a rounded count; the **CSV** keeps the plain
number and adds "rounded by YouTube" in the next column, which comes and goes with the
comments box. A text file without titles numbers its videos instead ("Video 1").

The CSV is made for Excel: UTF-8 with a byte order mark, the description on one line,
and any text that does not begin with a letter (dates, "00123", anything starting with
`=`, `+`, `-` or `@`) carries a leading tab, so Excel shows it as written and never
runs it as a formula. If your Windows uses a comma as the decimal sign, Excel expects
`;` between columns and shows each row in one cell; use Data > From Text/CSV instead.

## Large batches and YouTube's limits

YouTube temporarily blocks a connection that fetches many videos in a short time.
yt-dlp's documentation puts the limit at roughly 300 videos an hour, and Siphon reads
each video twice (once for its details, once to download it).

- YouTube downloads start 20 at once, then about two a minute. The list says so while
  it applies ("going slowly so YouTube doesn't block you"). A normal batch of 10 or 15
  videos is not slowed at all, and other sites never are.
- If YouTube refuses anyway, everything from YouTube waits 15 minutes and then
  continues. If it is refused again straight away, Siphon stops asking until you press
  "try now". Refused downloads go back in line; they are not marked as failed.
- For long lists there are "resume all" (everything stopped or failed) and
  "remove waiting" (everything that has not started).

This is a precaution, not a guarantee: YouTube does not publish its limits.

## Settings

Siphon's version and its update check, the download folder, default quality, default
format, browser cookies, a button to check the helper programs for updates, and a link
to uninstall Siphon.

Cookies are read from the chosen browser by yt-dlp at download time and are never saved
by this app. Chrome and Edge often block this on Windows; Firefox works reliably. Leave
them off unless a video needs them: with cookies on, lookups and downloads run under
your account.

## Where things are stored

| What | Where |
| --- | --- |
| Siphon itself | `%LOCALAPPDATA%\Siphon`, unless you pick another folder when installing |
| yt-dlp, ffmpeg, Deno | `%LOCALAPPDATA%\Siphon\bin` |
| What yt-dlp and Deno keep between runs | `%LOCALAPPDATA%\Siphon\cache` |
| Settings and the saved download list | `%APPDATA%\Siphon` |
| Downloads and stats files | Your Windows Downloads folder, unless changed in settings |
| Work in progress | A hidden `.siphon-partial` folder inside the download folder |
| Thumbnails seen in the channel view | The window's own cache, `%LOCALAPPDATA%\io.github.neqset.siphon` |

Each download works in its own subfolder of `.siphon-partial`, and only the finished
file is moved out, so partial files stay out of sight and a new download never
replaces an existing file (a second copy is saved as `name (2).ext`).

On first run the app downloads yt-dlp, ffmpeg and Deno from their official GitHub
releases and checks each file against its published SHA-256 checksum. Deno is the
JavaScript runtime yt-dlp needs for YouTube. On every launch yt-dlp and Deno are
checked and updated; ffmpeg publishes a new large build every day, so it is refreshed
once it is 30 days old, or straight away with the button in settings.

The window may only load its own files and pictures from YouTube's thumbnail server
(a Content Security Policy in `src-tauri/tauri.conf.json`); scripts that are not part
of the app cannot run in it.

## Uninstalling

Use the "uninstall Siphon" link at the bottom of Siphon's settings, or Windows
Settings > Apps > Installed apps > Siphon > Uninstall. Both open the same uninstaller.

It removes everything Siphon put on the PC: the program, its helper programs and their
caches, the settings and the saved download list, the window's stored data, the hidden
folders with unfinished downloads, and what updates left in the temporary folder.

- **Your downloaded videos and stats files are never touched.**
- Tick **"Keep my settings and download list"** in the uninstaller if you plan to
  install Siphon again. Unfinished downloads are kept with them.
- Updating Siphon removes nothing of yours.

Versions before 0.3.2 let yt-dlp and Deno keep a little data in two shared folders of
the Windows profile (`%USERPROFILE%\.cache\yt-dlp` and `%LOCALAPPDATA%\deno`).
Other programs may use those folders too, so the uninstaller leaves them alone; if
nothing else on the PC uses yt-dlp or Deno, they can be deleted by hand.

## Building from source

Requirements (Windows 10/11):

- [Node.js](https://nodejs.org) 22.18 or newer
- [Rust](https://rustup.rs)
- Microsoft C++ Build Tools ("Desktop development with C++")

```
npm install
npm run tauri dev                    # run the app while developing
npm run tauri build -- --no-bundle   # build only the .exe
```

The .exe is written to `src-tauri/target/release/siphon.exe`.

`npm run tauri build` also builds the installer and the signed update file, and for
that it needs the private half of the update key (`TAURI_SIGNING_PRIVATE_KEY`), which
only this project's release workflow has. If you publish your own version, make your
own key (`npm run tauri signer generate`) and put its public half and your own address
under `plugins > updater` in `src-tauri/tauri.conf.json`; otherwise your copy would
look for its updates here and refuse them.

Tests:

```
npm test                       # window logic, run directly by Node
cd src-tauri && cargo test     # backend
```

### Making a release

1. Set the new version number in `package.json`, `src-tauri/tauri.conf.json` and
   `src-tauri/Cargo.toml`.
2. Describe the changes under a `## <version>` heading in `CHANGELOG.md`. These lines
   are what the app shows when it offers the update.
3. Commit, then push a tag named after the version, for example `v0.3.1`.

The [release workflow](.github/workflows/release.yml) checks that the tag, the three
version numbers and the changelog agree, runs the tests, builds and signs the
installer, and publishes the release. Installed copies find it the next time they start.

## Project layout

```
index.html, src/        the window (HTML, CSS, TypeScript)
  main.ts               behaviour: paste, quality card, download list, settings
  channel.ts            the channel view
  pace.ts               slowing of large YouTube batches
  stats.ts              which downloads go into a stats file, and what a file can hold
  update.ts             what the window says about a new version of Siphon
  errors.ts             the helper programs' errors in plain words
  youtube.ts            recognising a YouTube video in a link
  api.ts                typed calls into the backend
  format.ts             sizes, speeds, times as text
  styles.css            the look
tests/                  tests for the window's logic and the release script
src-tauri/src/          the backend (Rust)
  tools.rs              first-run download and updates of yt-dlp, ffmpeg and Deno
  update.rs             finding and installing a new version of Siphon itself
  ytdlp.rs              reading a link: title, available qualities, playlists
  channel.rs            recognising a channel link, listing a channel
  stats.rs              a video's numbers, the text and CSV files
  download.rs           running a download, progress, stop/resume, disk check
  settings.rs           the settings
  paths.rs              where files are kept
  proc.rs               running helper programs without a console window
  leftovers.rs          keeping track of what an uninstall has to clear
src-tauri/tests/        sample yt-dlp answers used by the backend tests
src-tauri/windows/      the uninstaller's clean-up, and the installer's English texts
scripts/release.mjs     checks a release before it is built, reads its notes
.github/workflows/      the tests, and the build of each release
```

The app is built with [Tauri](https://tauri.app).

## Contributing

Bug reports and ideas are welcome in the
[issues](https://github.com/NEQSET/siphon/issues). For a code change, please open an
issue first if it is more than a small fix, and run both sets of tests before sending
a pull request.

## License

Siphon is free software under the [GNU General Public License](LICENSE), version 3 or
(at your option) any later version. In short: you may use, study, change and share it,
and if you share a changed version you must share its source code under the same
license. It comes with no warranty.

Siphon does not contain yt-dlp, ffmpeg or Deno; it downloads them as separate programs
and runs them. They are the work of their own authors under their own licenses.

## A note on use

Only download content you have the right to download, and respect each site's terms.
