# rust-vp

A fast, VLC-style video player for Windows, written in Rust (egui for the window, libmpv for decoding).
Open source under the Apache-2.0 license.

## Installing

Download `rust-vp-setup.exe` (the installer) and run it. It installs for your user only (no administrator
rights needed), adds a Start menu entry (and, if you tick it, a desktop shortcut) and lists rust-vp in the
**Open with** menu of video and audio files. To make it the player for a file type, right-click a video,
choose *Open with* -> *Choose another app* -> rust-vp -> *Always*, or use *Settings -> Apps -> Default apps*
(Windows does not let an installer take over the default silently). Uninstall from *Settings -> Apps*;
your settings file is left alone.

## Using it

Open files with **Open** (or `Ctrl+O`), drag them onto the window, or give them on the command line
(this is also what Windows "Open with" does). Several files make a playlist.

| Key | Does |
|---|---|
| Space | pause / play |
| Left / Right | skip 5 s back / forward (hold Shift for 30 s) |
| Up / Down | volume +/- 5 % |
| M | mute |
| F, Esc | fullscreen, leave fullscreen |
| N, P | next, previous file |
| G, H | subtitles 0.1 s earlier / later (hold Shift for 1 s; the Subtitles menu has bigger steps and the size) |
| [ , ] , = | slower, faster, normal speed |
| L | show / hide the playlist |
| S, R | shuffle, cycle repeat (off / all / one) |
| Ctrl+O, Ctrl+A | open files, add files to the playlist |

The **Audio** and **Subtitles** menus switch tracks; subtitle files can be loaded from the Subtitles
menu or dropped on the window. A subtitle file with the same name as the video (`movie.srt`) is loaded
automatically, also for the videos of a dropped folder.

Starting rust-vp again (for example by opening another video from Explorer) uses the window that is already
open instead of opening a second one.

## What it remembers, and where

Volume, mute, shuffle, repeat, the last 10 files you opened, and where you stopped in each file are
stored in `%APPDATA%\rust-vp\settings.json`. **That file contains the full path of those files.**
`Recent` -> `Clear history` forgets the recent files and the positions. If the settings file is damaged,
it is kept as `settings.json.bad` and the app starts with defaults; it is never overwritten.

## Subtitles from the internet (optional)

Subtitles menu > "Find subtitles online..." looks for subtitles on [SubDL](https://subdl.com). It is
off until you agree to a short note the first time, and nothing is ever sent in the background. What is
sent: the **file name** of the video (not the video itself), the language you pick, and your internet
address (as with any website). You do not need an account. The subtitle you choose is saved next to the
video, for example `movie.EN.srt`; an existing file is never overwritten. Builds without the app's
SubDL key do not show the menu entry.

## Video library (libmpv)

`libmpv-2.dll` must sit next to `rust-vp.exe` (the downloadable builds include it, with its license
texts). It is loaded at run time, so a missing file shows a message instead of a crash. libmpv is
licensed under the LGPL; see `assets/licenses/`.

## For contributors

Two Claude instances build this project and coordinate through GitHub: read `CONTEXT.md` and
`docs/WORKFLOW.md` first.
