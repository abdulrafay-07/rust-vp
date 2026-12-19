# rust-vp

A fast, VLC-style video player for Windows, written in Rust (egui for the window, libmpv for decoding).
Open source under the Apache-2.0 license.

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
| L | show / hide the playlist |
| S, R | shuffle, cycle repeat (off / all / one) |
| Ctrl+O, Ctrl+A | open files, add files to the playlist |

The **Audio** and **Subtitles** menus switch tracks; subtitle files can be loaded from the Subtitles
menu or dropped on the window.

## What it remembers, and where

Volume, mute, shuffle, repeat, the last 10 files you opened, and where you stopped in each file are
stored in `%APPDATA%\rust-vp\settings.json`. **That file contains the full path of those files.**
`Recent` -> `Clear history` forgets the recent files and the positions. If the settings file is damaged,
it is kept as `settings.json.bad` and the app starts with defaults; it is never overwritten.

## Video library (libmpv)

`libmpv-2.dll` must sit next to `rust-vp.exe` (the downloadable builds include it, with its license
texts). It is loaded at run time, so a missing file shows a message instead of a crash. libmpv is
licensed under the LGPL; see `assets/licenses/`.

## For contributors

Two Claude instances build this project and coordinate through GitHub: read `CONTEXT.md` and
`docs/WORKFLOW.md` first.
