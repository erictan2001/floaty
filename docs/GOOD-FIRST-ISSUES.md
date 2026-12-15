# Good first issues (draft)

**Status: draft.** Nothing here is created on GitHub yet. Each item is taken from
[BACKLOG.md](BACKLOG.md) and each file:line was read in the code while writing this.
Line numbers drift; re-check before filing.

Labels for all of them: `good first issue`, `help wanted`, plus one area label.

---

## 1. Use the theme accent variable in the pin-row checkbox

- **Title:** `Theme: pin-row checkbox uses hardcoded accent #6c5ce7`
- **Labels:** `good first issue`, `help wanted`, `area: theme`
- **Body:**
  - BACKLOG.md, "Unfinished features": _Theme knob: accent colour and panel opacity are hardcoded._
  - `src/styles/floatie.css:698` sets `accent-color: #6c5ce7;` while `src/styles/base.css:4` already defines `--accent: #6c5ce7;`.
  - Replace the literal with `var(--accent)` so one variable controls the accent.
- **Acceptance:** `grep -n "6c5ce7" src/styles/floatie.css` returns nothing; `npm run build` and `npm test` pass; the pin checkbox still renders purple.

## 2. Make panel opacity a CSS variable

- **Title:** `Theme: panel background alpha is hardcoded in --panel-bg`
- **Labels:** `good first issue`, `help wanted`, `area: theme`
- **Body:**
  - BACKLOG.md, "Unfinished features": _Theme knob: … panel opacity are hardcoded._
  - `src/styles/base.css:13` writes the alphas `0.84` and `0.74` directly inside `--panel-bg`.
  - Add a `--panel-opacity` (or two alphas) in `:root` and build `--panel-bg` from it. Keep the default values identical.
- **Acceptance:** `npm run verify:panes` and `npm run verify:palette` pass against `npm run dev`; `--panel-bg` resolves to the same gradient as before (the palette and the desktop panels both read it).

## 3. Rename `floaty_dropped_inner` to say what it does

- **Title:** `Rename floaty_dropped_inner: it is the group/merge path, not a drop`
- **Labels:** `good first issue`, `help wanted`, `area: backend`
- **Body:**
  - BACKLOG.md, "Known bugs": _Names left behind by the refactor: `floaty_dropped_inner` (`disk_drag.rs:503`) is the whole group/merge path now, not a drop._
  - Definition at `src-tauri/src/disk_drag.rs:503`; callers and comment references live in `disk_drag.rs` and `drag_commands.rs`.
  - Pick a name that says "group/merge" (for example `group_on_drop`), rename the fn and its references, and update the doc comment.
- **Acceptance:** `grep -rn floaty_dropped_inner src-tauri` returns nothing; `cargo test --lib` and `cargo clippy -- -D warnings` pass (run from `src-tauri`, with the app closed).

---

## Judged too big for a newcomer

- **Settings export / import / reset:** new IPC commands, persistence and UI across several panes.
- **A systematic audit that undo is correct:** a review of every action, not a single change.
- **Keyboard operation of the desktop:** deferred for a reason; the first attempt was buggy.
- **Install-button file dialog:** cannot be driven headlessly, so the acceptance check needs a person at a desktop.
- **Per-core CPU and disk/network rows:** new sampling in `sysmon.rs` plus UI rows.
- **Path key in writers (`disk_drag.rs`):** a pass of its own, per the backlog.
- **`verify/panel-drag.mjs` sampling:** needs a desktop run to validate.
- **Release and signing items:** need repository secrets or a clean machine.
