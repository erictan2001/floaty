# Backlog

Known work, unfixed, written down the moment it is found. A line here is not a promise to
do it; it is a promise not to forget it. When something is fixed, delete the line.

## Known bugs

- The path key is honoured in `widget_path`, `record_path` (`app_discovery_launch.rs`,
  `desktop_actions.rs`, `disk_drag.rs`), and the launcher, while `disk_drag.rs` creation/write
  sites still write `"path"`/`"target"` directly (:743, :907, :915, :1235, :1257). An installed plugin
  with `pathKey: "where"` works for reading, launching, resolving icons, renames, and root drops,
  until `disk_drag.rs` creation paths adopt `plugins::path_key(kind)`.
- The first overlay load after a dev-tree restart is slower than it looks: a cold Vite serves
  `src/bootstrap.ts` in ~45s on an idle machine and was measured at 86s while the machine was
  busy, with the page's boot landing at 132s — so a probe that samples the DOM once reports
  "0 mounted, 44 belong here" on an app that is perfectly healthy. `verify:app` waits for the
  mount (240s) and `attach()` for the bridge (180s), both sized from those measurements; a
  probe that samples once instead is still wrong. That is also the shape of the older
  "`app-ready` times out even when the app is up" report, which has not reproduced since the
  liveness check moved into `attach()`.
- Names left behind by the refactor: `floaty_dropped_inner` (`disk_drag.rs:503`) is the whole
  group/merge path now, not a drop.
- `placement.clampTo` is the clamp, but appicon clamps flush to the edge while folder keeps 16px clear
  (`appicon.ts:305-306`, `folder.ts:141-145`, `:327-328`). The duplicated constant is folded into `GRID.edge`;
  whether the two _semantics_ should be one is a design call nobody has made.
- `verify/panel-drag.mjs`'s 12×100ms cadence is the instrument, but the loop ends on a stopwatch: a snap-back
  slower than 1.2s reports "no sample — it was where it ended" and exits 0. Waiting for the record to stop
  moving would be a different probe.

## Process

- Nothing before publication installs the built installer and opens the app, so nothing yet
  proves an installer installs and the app opens - the clean-machine check in
  [MATURITY](MATURITY.md) is where that belongs. What the guards do cover, and why the other
  two gaps are accepted, is in
  [RELEASING](RELEASING.md#what-is-checked-before-a-release-goes-out).
- `sync-main-version` pushes its bump commit with `GITHUB_TOKEN`, so that commit does not
  trigger CI, and branch protection on `main` would reject it outright. The job fails loudly
  and `npm run sync:version -- vX` is the manual repair, but the gap is real. A withdrawn
  release also leaves `main` claiming a version that is no longer live.

## Unfinished features

- Keyboard operation of the desktop (deferred: the first implementation was buggy).
- A systematic audit that undo is correct for every action, not only the tested ones.
- The install-button file dialog cannot be driven headlessly, so that path is untested.
- Theme knob: accent colour and panel opacity are hardcoded.
- Settings export / import / reset.
- Per-core CPU and disk/network rows in the system monitor.
- Upgrade PixiJS (`pixi.js` / `@pixi/unsafe-eval` `^6.5.10`) and Live2D integration (`pixi-live2d-display` `^0.4.0`) to PixiJS v8 once `pixi-live2d-display` compatibility is verified (tracked alongside third-party Cubism Core runtime constraints in [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md)).
