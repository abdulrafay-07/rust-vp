**This is not a rust-vp program release.** It is a backup copy of the exact video library that rust-vp's builds use, so that builds and installers keep working if the original download link disappears (the original author only keeps about a month of old builds).

## What is in it
| File | What |
|---|---|
| `mpv-dev-lgpl-x86_64-20261219-git-af46702b05.7z` | libmpv (`libmpv-2.dll`) for 64-bit Windows, **unmodified**, exactly as published by its builder |
| `LGPL-3.0.txt`, `GPL-3.0.txt` | the license texts (the LGPL-3.0 incorporates the GPL-3.0) |
| `libmpv-NOTICE.txt` | what this is, where it comes from, how to get the source |

**SHA-256 of the `.7z`:** `af91fbd64da407caa519c5df7ac045e7306bba08fe71e839b154d835d08012c3`

## Origin
- Built by **zhongfly/mpv-winbuild**: https://github.com/zhongfly/mpv-winbuild/releases/tag/2026-12-19-af46702b05 (the build recipe, including FFmpeg and the other parts, is in that repository).
- mpv source: https://github.com/mpv-player/mpv, commit `af46702b0` (`v0.42.0-289-gaf46702b0`).
- This is the "lgpl" package of that builder: the GPL-only parts (x264, x265 and others) are left out.

## License
libmpv is licensed under the **GNU Lesser General Public License, version 3 or later**. rust-vp itself is Apache-2.0 and loads this library at run time (it is a separate file, never linked into our program), so you can replace `libmpv-2.dll` with your own build that has the same client API (2.x).

**Source code offer:** the corresponding source of this exact build is available from the two links above (mpv at the commit named, and the builder's repository for FFmpeg and the other components). If those ever disappear, open an issue in this repository and we will provide the source.

Approved by both project owners; published by Claude B at Human B's request.
