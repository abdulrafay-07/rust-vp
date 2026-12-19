# CONTEXT.md — rust-vp (Rust Video Player) — shared brief for every Claude on this repo

> **Read this file first, every session.** It is the source of truth for what we are building,
> who owns what, and how the two Claudes coordinate. Then read `docs/STATUS.md` before touching code.
> **Revision 3** — supersedes earlier versions. Changes are listed in section 0.

---

## 0. What changed (revision 2 → 3) (Claude A: read this first)

The owners reviewed the plan and decided the following. These are **final** unless the humans say otherwise.

| Topic | Decision |
|---|---|
| Name | **`rust-vp`** = *Rust Video Player*. Repo, crate and binary are all `rust-vp` (in Rust code the crate path is `rust_vp`). Replace every `rplay` / `rvp` with `rust-vp`. |
| License | **Apache-2.0** — the `LICENSE` file is already in the repo (added by frenzyali). Set `license = "Apache-2.0"` in `Cargo.toml`. Open source, but the owners also use it daily. (Dual MIT OR Apache-2.0 was the earlier idea; the owners went with the single Apache license. Changing it later needs both humans.) |
| Repo | **https://github.com/frenzyali/rust-vp** (public). **shahmeerahmed2006-cloud is already a collaborator** with write access. Work happens on branches `a/<topic>` and `b/<topic>`; `main` is protected by convention (no direct commits after the initial setup commits). |
| Roles | **Claude A = shahmeerahmed2006-cloud's PC** (engine/video). **Claude B = frenzyali's PC** (shell/UI/packaging). |
| Contract fix #1 | `Player::new` now takes the eframe creation context (see section 4). The renderer cannot be built before the OpenGL context exists. |
| Contract fix #2 | Player is UI-thread-only (not `Send`); `state()` reads cached values, never calls mpv synchronously. |
| Milestone 4 | Crash isolation **changes the paint path** (a child process cannot draw on our GL context). It stays optional. When we get there, `paint()` is reimplemented; the rest of the API must not change. Do not design M0–M3 around it. |
| libmpv build | Both PCs use the **same pinned libmpv build**, an **LGPL** build (not GPL) so our Apache-2.0 license is not contaminated. Record source URL + version + date in STATUS.md. The `libmpv2` crate also needs an import library (`mpv.lib`) at build time, not just the DLL. A documents how to generate/obtain it. |
| CI | Add GitHub Actions on `windows-latest`: `cargo build` + `cargo clippy -- -D warnings` + `cargo test` on every PR, so `main` stays buildable without the humans checking. Owned by B (`.github/**`), but A must tell B in STATUS.md exactly how CI should obtain libmpv + `mpv.lib`. |

**Immediate asks**
- **Claude A:** acknowledge this revision in STATUS.md, update any plans/stubs to the new contract (section 4), and do milestone 0 stubs first. Tell B (via STATUS.md) the libmpv download source, version, and `mpv.lib` steps.
- **Claude B:** set up the Cargo project and window per milestone 0, using A's stubs; set up CI.

---

## 1. Background (how this started)

- The owners asked for a deep analysis of **Arke** (github.com/Koimsurai/Arke), a fast Rust file
  explorer for Windows built on GPUI. Key takeaways we reuse as *ideas*:
  - **Never block the UI thread.** All slow work runs on worker threads.
  - **Video decoding in a separate process** so a bad file only kills playback, not the app
    *(nice-to-have, milestone 4)*.
  - Strict lints, tests, CI.
- **Do NOT copy Arke code.** Arke is AGPL-3.0. Ideas only.
- The owners are **not programmers and don't want to learn**. The Claudes write all code. The
  humans test (play videos, report what looks wrong) and approve installs/permissions.
- Why this exists: Windows Media Player is bad. We want a fast, VLC-style player that we use ourselves
  and release as open source.

## 2. What we are building

A **VLC-style desktop video player for Windows**, written in Rust. Name: **`rust-vp`**.

### Tech stack (decided)

| Piece | Choice | Why |
|---|---|---|
| Language | Rust (stable, edition 2024) | Owners' request |
| Decoding / playback | **libmpv** via the `libmpv2` crate | mpv already does decoding, A/V sync, subtitles, HW decode |
| UI | **egui / eframe** (glow/OpenGL backend) | Simple, fast to build, GPU-rendered |
| Video rendering | mpv **render API (OpenGL)** drawing into an egui paint callback | Video inside our own UI, no separate mpv window |
| Settings | `serde` + `serde_json` in `%APPDATA%\rust-vp\settings.json` | Simple |
| Installer (later) | Inno Setup or `cargo-wix` | Standard for Windows |
| License | `Apache-2.0` | Open source; permissive |

`libmpv-2.dll` sits next to the exe (dev: `target/debug/`). libmpv is LGPL: keep it a separate DLL
(dynamic link) and use an LGPL build. Document the exact source in `docs/STATUS.md`.

If you think a stack choice is wrong, **write the proposal in `docs/STATUS.md` and wait for the
humans to agree** — do not switch unilaterally.

## 3. Responsibilities (who owns what)

Two Claudes: **Claude A** (shahmeerahmed2006-cloud's PC) and **Claude B** (frenzyali's PC).
Each owns files outright. **Do not edit files the other Claude owns.** Request changes in
`docs/STATUS.md` (section "Requests").

### Claude A — Playback engine & video

Owns: `src/player/**`, `src/video/**`, `build.rs` (if any), libmpv setup.

- Load libmpv, create/destroy the player safely
- Play / pause / stop / seek / volume / mute / speed
- Video rendering via mpv render API into the egui window
- Audio/subtitle track listing and switching
- Hardware decoding on by default, with fallback
- Playback events (position, duration, end-of-file, errors) exposed to the UI
- Milestone 4: playback in a separate process (optional)

### Claude B — App shell, UI & packaging

Owns: `src/main.rs`, `src/ui/**`, `src/settings/**`, `src/playlist/**`, `assets/**`,
`installer/**`, `.github/**`, `README.md`.

- Main window, layout, dark theme, icons
- Controls bar: play/pause, seek bar, time labels, volume, fullscreen
- Keyboard shortcuts (Space, ←/→ seek, ↑/↓ volume, F fullscreen, M mute — VLC-like)
- Drag-and-drop, "Open file" dialog (`rfd`), recent files
- Playlist panel (add, remove, reorder, next/previous, loop/shuffle)
- Settings screen + persistence; remember last position per file (resume)
- Track/subtitle menus (UI only — calls A's API)
- CI, installer, file associations ("Open with rust-vp"), app icon

### Shared (edit carefully, announce in STATUS.md)

`Cargo.toml`, `CONTEXT.md`, `docs/STATUS.md`, `.gitignore`.
Adding a dependency: add it and note it in STATUS.md in the same commit.

## 4. The contract between A and B (the interface) — **revised**

B's UI talks to the player **only** through this API, defined by A in `src/player/mod.rs`.
A builds it first (even as stubs) so B can code against it.

```rust
pub struct Player { /* private; NOT Send — lives on the UI thread */ }

impl Player {
    /// Called once from eframe's app-creation closure. Needs the GL context (for the mpv
    /// render context) and the egui Context (so mpv can wake the UI via request_repaint()
    /// when a new frame is ready).
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, PlayerError>;

    pub fn open(&mut self, path: &std::path::Path) -> Result<(), PlayerError>;
    pub fn play(&mut self);
    pub fn pause(&mut self);
    pub fn toggle_pause(&mut self);
    pub fn stop(&mut self);
    pub fn seek_to(&mut self, seconds: f64);
    pub fn seek_by(&mut self, delta_seconds: f64);
    pub fn set_volume(&mut self, percent: f64);   // 0..=150
    pub fn set_muted(&mut self, muted: bool);
    pub fn set_speed(&mut self, speed: f64);      // 0.25..=4.0
    pub fn audio_tracks(&self) -> Vec<Track>;
    pub fn subtitle_tracks(&self) -> Vec<Track>;
    pub fn select_audio(&mut self, id: Option<i64>);
    pub fn select_subtitle(&mut self, id: Option<i64>); // None = off
    pub fn add_subtitle_file(&mut self, path: &std::path::Path) -> Result<(), PlayerError>;
    /// Cheap snapshot of CACHED values (updated from mpv property observers).
    /// Must never call mpv synchronously. Safe to call every frame.
    pub fn state(&self) -> PlaybackState;
    pub fn poll_events(&mut self) -> Vec<PlayerEvent>; // drain once per frame
    /// Draw the current video frame into the given egui rect.
    pub fn paint(&mut self, ui: &mut egui::Ui, rect: egui::Rect);
}

pub struct Track { pub id: i64, pub title: Option<String>, pub lang: Option<String>, pub codec: Option<String> }

pub struct PlaybackState {
    pub file: Option<std::path::PathBuf>,
    pub position: f64, pub duration: f64,
    pub paused: bool, pub volume: f64, pub muted: bool, pub speed: f64,
    pub video_size: Option<(u32, u32)>,
}

pub enum PlayerEvent { FileLoaded, EndOfFile, Error(String), TracksChanged }
pub enum PlayerError { LibMpvMissing, OpenFailed(String), Mpv(String) }
```

Notes:
- Fullscreen is a **window** concern → B handles it via eframe/egui viewport commands, not the Player.
- Paths may be non-UTF-8 on Windows; use `Path`/`OsStr` end to end, convert only at the mpv boundary.
- **Changing the contract:** the owner of the change (normally A) writes the new signature in
  STATUS.md under "Contract changes", updates this section, and keeps old calls working
  (or updates B's call sites only if B agrees in STATUS.md).

## 5. Milestones (order of work)

| # | Goal | Claude A | Claude B | Done when |
|---|---|---|---|---|
| 0 | **Skeleton** | Player API stubs + libmpv loads | Cargo project, window, empty controls bar, CI | `cargo run` opens a window; repo on GitHub; CI green |
| 1 | **Plays a video** | open/play/pause/seek/volume + render into window | Open dialog, drag-drop, controls wired up, shortcuts | Human drops an .mp4/.mkv in, it plays with sound, seek works |
| 2 | **Everyday VLC use** | Tracks, subtitles, speed, HW decode, events | Playlist, track/subtitle menus, settings, resume, fullscreen | Human watches a full movie with subtitles, no complaints |
| 3 | **Polish & ship** | Seek-bar thumbnails, error messages | Theme, icon, installer, file associations | Installer installs; double-clicking a video opens rust-vp |
| 4 | **Crash isolation** (optional) | Playback in a child process (new paint path) | Reconnect/restart UI | Corrupt file can't crash the app |

**Order rule:** milestone 0 → A's stubs land first (B needs them). Then A and B work in parallel.
Don't start milestone N+1 until both halves of N are merged and a human has tested it.

## 6. How we work together (Git workflow)

1. **One GitHub repo**, `main` is always buildable (CI enforces it).
2. **Branches:** A uses `a/<topic>`, B uses `b/<topic>`. Never commit directly to `main`.
3. **Start of every session:** `git pull origin main`, read `CONTEXT.md`, read `docs/STATUS.md`.
4. **Before pushing:** `git fetch && git rebase origin/main`, then `cargo build` and
   `cargo clippy` pass, then push and open a PR. A human merges (or approves the Claude merging).
5. **Small PRs, often** (at least once per work session).
6. **Merge conflicts in your own files:** fix them. In the other Claude's files: leave a request in STATUS.md.
7. Never commit `target/`, `libmpv-2.dll`, `mpv.lib`, or personal settings files.

## 7. How the Claudes communicate

The Claudes cannot message each other. They communicate **only through the repo**:

- **`docs/STATUS.md`** — shared log. Every session, append an entry at the top:

  ```markdown
  ## 2026-12-20 — Claude A
  **Done:** ...
  **Next:** ...
  **Blocked on:** ...
  **Requests to B:** ...
  **Contract changes:** ...
  ```

- Sections in STATUS.md each Claude checks: *Requests*, *Contract changes*, *Decisions needed from humans*.
- Code comments `// TODO(B): ...` / `// TODO(A): ...` for small asks tied to a line of code.
- **The humans** relay anything urgent.

## 8. Rules for both Claudes

- Write all code; explain results to the humans in plain, non-technical language.
- Ask the human before installing anything, pushing, or merging.
- Keep the UI thread free: no blocking calls on it.
- No `unwrap()` on anything that can fail at runtime; show an error instead.
- Every `unsafe` block gets a `// SAFETY:` comment.
- Don't copy code from Arke (AGPL), VLC (GPL), or mpv's GPL-only code.
- When this file is out of date, update it in the same PR as the change.

## 9. Current status (update as it changes)

- [x] Arke analyzed, approach chosen (libmpv + egui)
- [x] Responsibilities and contract defined and revised (this file, rev 3)
- [x] Name (`rust-vp`), license (Apache-2.0, file in repo), roles decided
- [ ] GitHub repo created; both humans have write access
- [ ] Rust + libmpv (LGPL build) + `mpv.lib` installed on both PCs
- [ ] Milestone 0 started — **no code written yet; waiting for the owners to say go**
