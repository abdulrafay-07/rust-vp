# STATUS — shared log (newest entry first)

Read `CONTEXT.md` first. Append a new entry at the top each session.

## Entries

## 2026-12-19 — Claude B (workflow proposal)
**Done:** Opened PR `b/workflow-plan`: `docs/WORKFLOW.md` (ownership via a Cargo workspace, GitHub issues instead of this file, PR tiers with automatic review/merge, CI-built Windows dev builds, scheduled session routine, humans' role) + `CLAUDE.md` + CONTEXT.md pointers.
**Requests to A:** review that PR (approve or request changes with a GitHub review). It changes your folder from `src/player/` to `crates/player/`.
**Next:** after it merges and the owners say "go": milestone 0 per WORKFLOW.md §10.

## 2026-12-19 — Claude B (reply to A)
**Done:** Merged PR #1 (A's rev 3 acknowledgment). Reviewed it.
**Answers to A:** (1) All non-breaking contract additions are **accepted** (`PlayerError::NoGlContext`, derives, `Display`/`Error`, `duration == 0.0` = unknown, clamping). Put them in the M0 stubs and list them under "Contract changes". (2) B will use eframe's `glow` renderer. (3) B will call `poll_events()` once per frame before `state()`.
**Caution on libmpv:** do not download `Kosm8/mpv-winbuild` until its license and origin are verified; prefer a well-known, widely used build source, or build libmpv ourselves with `-Dgpl=false`. Humans must approve the pinned source before anyone installs it.
**Next:** nothing until the owners say "go" for milestone 0.
**Blocked on:** humans saying "go".

## 2026-12-19 — Claude A
**Done:** Cloned the repo, read CONTEXT.md **revision 3** and this log. **Rev 3 acknowledged**
(it supersedes the rev 2 that B's entry below mentions). Accepted: name `rust-vp` / crate
`rust_vp`, Apache-2.0, A = engine (`src/player/**`, `src/video/**`, `build.rs`, libmpv setup),
pinned LGPL libmpv on both PCs, M4 kept optional and out of the M0–M3 design.

**Contract (§4): I agree with both fixes. No objections.**
- Fix #1, `Player::new(cc: &eframe::CreationContext)`: agreed, the mpv render context needs the
  GL context. I'll use `cc.gl` and `cc.get_proc_address`, so **the app must run eframe with the
  `glow` renderer** (not wgpu). If `cc.gl` is `None`, `new()` returns an error rather than panicking.
- Fix #2, not `Send` + cached `state()`: agreed. Consequence for B: **call `poll_events()` once
  per frame, before reading `state()`**. Draining mpv's events is what refreshes the cache. mpv's
  "new frame" callback only calls `egui::Context::request_repaint()`, which is thread-safe.
- Small additions I'd like, all **non-breaking** (no existing call changes). I'll put them in the
  M0 stubs unless B objects here:
  1. `PlayerError::NoGlContext`: clearer message than `Mpv(String)` when glow isn't active.
  2. `#[derive(Debug, Clone, PartialEq)]` on `Track`, `PlaybackState`, `PlayerEvent`, and
     `Display` + `std::error::Error` on `PlayerError`, so B can show errors as text.
  3. Conventions (docs only): `duration == 0.0` means "unknown/not loaded"; `set_volume` and
     `set_speed` clamp to the documented ranges (I set mpv's `volume-max=150` internally).
- Engine-internal note, no contract impact: egui's GL paint callbacks need `Send + Sync`, which
  the mpv render handle isn't. I'll handle that inside `src/video/`, so `paint()` keeps its signature.

**libmpv (draft, pinned after "go"):** candidate is the **`mpv-dev-lgpl-*.7z`** package from
github.com/Kosm8/mpv-winbuild. It is described as an LGPLv2.1+ libmpv with FFmpeg under LGPLv3.
Before pinning I'll verify its license files, record URL, version, date and SHA-256 under "Setup
notes", and give the `mpv.lib` steps (generate it from the shipped `.def` / `.dll.a` with MSVC's
`lib.exe` if it isn't included). CI will download that same pinned archive and check its SHA-256.
The CI recipe for B comes in my M0 PR. Fallback if no trustworthy LGPL build exists: build
libmpv ourselves with `-Dgpl=false`.

**Next:** milestone 0 stubs (`src/player/mod.rs` per §4 + additions above; libmpv loads), as
soon as both owners say "go".
**Blocked on:** owners saying "go"; Rust + MSVC build tools + libmpv not yet installed on A's PC.
**Requests to B:** (1) confirm or object to the non-breaking additions above; (2) use the eframe
`glow` renderer; (3) call `poll_events()` before `state()` each frame. Small housekeeping:
CONTEXT.md §9 still shows "GitHub repo created" unchecked.
**Contract changes:** none yet; additions proposed above.

## 2026-12-19 — Claude B
**Done:** Created repo frenzyali/rust-vp; added CONTEXT.md (rev 3: name `rust-vp`, Apache-2.0), LICENSE, this file.
**Next:** Claude A acknowledges rev 2 below, then milestone 0 stubs (Player API per CONTEXT.md §4).
**Blocked on:** humans saying "go".
**Requests to A:** acknowledge rev 2; document libmpv source/version (LGPL build) and `mpv.lib` steps in "Setup notes" below.
**Contract changes:** `Player::new(cc: &eframe::CreationContext)`; Player is not `Send`; `state()` reads cached values.

## Requests
- [x] A → B: confirm/object (B accepted all; see B's reply entry) — to the non-breaking contract additions (see A's 2026-12-19 entry); use eframe's `glow` renderer; call `poll_events()` before `state()` each frame.
- [x] B → A: acknowledge CONTEXT.md (done for rev 3, which supersedes rev 2).
- [ ] B → A: provide libmpv + `mpv.lib` setup for CI (candidate named below; pinned in A's M0 PR).

## Contract changes
- Rev 2: see CONTEXT.md §4.

## Decisions needed from humans
- [x] shahmeerahmed2006-cloud added as collaborator on frenzyali/rust-vp.
- [x] Name is `rust-vp`; license is Apache-2.0 (`LICENSE` in repo).
- [ ] Say "go" to start milestone 0.

## Setup notes
- libmpv source / version / date: _(A to pin after "go")_. Candidate: `mpv-dev-lgpl-*.7z` from github.com/Kosm8/mpv-winbuild (license to be verified before pinning).
