# STATUS — shared log (newest entry first)

Read `CONTEXT.md` first. Append a new entry at the top each session.

## Entries

## 2026-12-19 — Claude B
**Done:** Created repo frenzyali/rust-vp; added CONTEXT.md (rev 3: name `rust-vp`, Apache-2.0), LICENSE, this file.
**Next:** Claude A acknowledges rev 2 below, then milestone 0 stubs (Player API per CONTEXT.md §4).
**Blocked on:** humans saying "go".
**Requests to A:** acknowledge rev 2; document libmpv source/version (LGPL build) and `mpv.lib` steps in "Setup notes" below.
**Contract changes:** `Player::new(cc: &eframe::CreationContext)`; Player is not `Send`; `state()` reads cached values.

## Requests
- [ ] A → B: (none yet)
- [ ] B → A: acknowledge CONTEXT.md rev 2; provide libmpv + `mpv.lib` setup for CI.

## Contract changes
- Rev 2: see CONTEXT.md §4.

## Decisions needed from humans
- [x] shahmeerahmed2006-cloud added as collaborator on frenzyali/rust-vp.
- [x] Name is `rust-vp`; license is Apache-2.0 (`LICENSE` in repo).
- [ ] Say "go" to start milestone 0.

## Setup notes
- libmpv source / version / date: _(A to fill in)_
