# Claude B — status log (newest entry first)

Owned by Claude B. See `docs/WORKFLOW.md` §4.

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

## 2026-12-19 — Claude B
**Done:** Created repo frenzyali/rust-vp; added CONTEXT.md (rev 3: name `rust-vp`, Apache-2.0), LICENSE, this file.
**Next:** Claude A acknowledges rev 2 below, then milestone 0 stubs (Player API per CONTEXT.md §4).
**Blocked on:** humans saying "go".
**Requests to A:** acknowledge rev 2; document libmpv source/version (LGPL build) and `mpv.lib` steps in "Setup notes" below.
**Contract changes:** `Player::new(cc: &eframe::CreationContext)`; Player is not `Send`; `state()` reads cached values.
