# Working on Floaty

How to build it, run it while you change it, and check your work before it
goes anywhere.

## Requirements

- Windows 10 or 11 (Win32 shell, Recycle Bin and WASAPI loopback are used
  directly). Windows 10 needs the WebView2 runtime; Windows 11 ships it.
- Rust (stable) and Node 21+ (CI uses Node 22; verification probes rely on Node's global `WebSocket`).

## Building

### Development

```powershell
npm install
npm run tauri dev
```

`tauri dev` starts Vite on `http://localhost:1420` and a debug build that loads its
pages from it, so the frontend reloads as you edit while the Rust side is
recompiled and the app restarted when that changes. Two environment harnesses help
when reproducing something:

```powershell
$env:FLOATY_OPEN_SETTINGS=1   # open the settings window on boot
$env:FLOATY_DEMO=1            # float a few sample apps and a clock
```

Two things worth knowing before they cost you an afternoon:

- A running app locks its own executable, so `cargo build` (and the link step of
  `cargo test`) fails with `Access is denied` until you quit Floaty. The dev tree
  rebuilds by itself, so close the app when you want to build or test by hand.
- A debug build expects that dev server: launch it with nothing listening on
  `:1420` and the windows come up empty.

## Checks

```powershell
npm run lint               # format + plugin + version + cross-boundary contracts + tsc
npm run check:contracts    # IPC args, capability coverage, probe checks, invariants, doc links
npm run check:examples     # verify example plugins import cleanly
npm run format:write       # auto-format with Prettier
npm test                   # vitest: pure logic + happy-dom widget lifecycle tests
cargo test                 # Rust backend unit & integration tests, run from src-tauri
cargo fmt --check          # rustfmt formatting check (in src-tauri)
cargo clippy --all-targets -- -D warnings # Clippy linter checks (in src-tauri)
npm run verify:panes       # render every settings pane headlessly (needs npm run dev)
npm run verify:palette     # keyboard-drive the launcher palette (needs npm run dev)
npm run verify:show-desktop # isolated Win32 Z-order & Show Desktop probe
```

`verify/` holds the probes for the two halves `cargo test` cannot reach: the pages,
and the running app. They need no dependencies and they talk to the real thing — the
pane probe drives the real pane code with the IPC stubbed, the app probe drives the
real store through the real IPC. [verify/README.md](../verify/README.md) says what each
one catches and the four rules for writing another.

`npm test` runs the TypeScript unit tests (vitest) over the pure logic in
`src/widgets/lib.ts` — placement, geometry, the physical-to-virtual mapping and
presence. It needs no app, no window and no Chrome, which makes it the fastest of the
three and the one to reach for first: that is where the coordinate bugs have lived.

The backend tests cover the watcher, the shortcut and grouping rules, the plugin
manifests, the icon store (including a real recycle-and-restore round trip), undo
steps and the disk moves they reverse, the desktop-layer window policy and how an
older settings file loads.
`scripts/check-plugins.mjs` fails the build when the plugin listed in the backend
registry and the one registered in the frontend disagree, which is the one mistake
that is easy to make and invisible at runtime. (Quit Floaty first: the running app
locks the executable the test link step needs.)

## Continuous integration

Two tiers.

**Pull requests** (`.github/workflows/ci.yml`) run the fast gates: `format:check`,
`check:plugins`, `check:examples`, `check:version`, `check:contracts`, `tsc --noEmit`,
`npm test`, `npm run build`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
`cargo test --lib`, and the two page probes that need nothing but a dev server —
`verify:panes` and `verify:palette`. `verify:app` is deliberately absent: it talks to
a _running_ floaty over its debug port, and a pull-request runner has no desktop to
put one on.

**Nightly** (`.github/workflows/nightly.yml`, job `nightly-checks` + `installer`) is
the slow half: the whole `cargo test` suite rather than `--lib` alone, all three
headless page probes (`verify:panes`, `verify:palette`, `verify:trail-page`), the
isolated fixture probes (`verify:show-desktop`, `verify:redo`, `verify:drag`,
`verify:presence`), the attach-mode probes (`verify:app`, `verify:arrangement`,
`verify:image-thumbnail`, `verify:stranded`, `verify:panel-drag`), and a real NSIS
installer build verified with `scripts/verify-updater-feed.mjs` and then discarded.
A hosted runner has no desktop to put the app on, so probes that need a live desktop
exit 2 and are recorded as skipped rather than counted as green; dispatch the workflow
with `start_app: true` from a runner that has a desktop to run them for real.

![The Diagnostics pane: the desktop's state now, with monitors, windows, disk and the log folded below](../screenshots/diagnostics-pane.png)

## Project layout

Top-level directories only (avoid hand-listing individual files that drift over time):

| Path                      | Owns                                                                                                     |
| ------------------------- | -------------------------------------------------------------------------------------------------------- |
| `src/`                    | plain-DOM TypeScript frontend (`overlay.ts`, `palette.ts`, `settings/`, `widgets/`, `styles/`)           |
| `src-tauri/src/`          | Rust backend (Win32 pinning, store, watcher, plugins, scenes, focus, audio, sysmon)                      |
| `src-tauri/capabilities/` | per-window Tauri capability manifests                                                                    |
| `scripts/`                | build/CI guards (`check-plugins`, `check-contracts`, `check-examples`, `check-version`, release helpers) |
| `verify/`                 | headless CDP page probes and isolated `Fixture` live-desktop probes                                      |
| `examples/plugins/`       | worked third-party example plugins (`countdown`, `trail`, `zen`)                                         |
| `docs/`                   | the 5 living technical docs below + immutable historical ADRs in `docs/adr/`                             |

## Documentation ownership

Each cross-cutting fact has **one canonical owner** — update it there and link to it from
other docs rather than duplicating tables or counts (`docs/adr/` files are immutable
point-in-time records):

| Fact                                                     | Canonical owner                                                                |
| -------------------------------------------------------- | ------------------------------------------------------------------------------ |
| Architecture, vocabulary, widgets, Settings & data files | [docs/ARCHITECTURE.md](ARCHITECTURE.md)                                        |
| Subsystem invariants & regression rules                  | [docs/INVARIANTS.md](INVARIANTS.md)                                            |
| Threat model, capabilities & plugin trust grants         | [SECURITY.md](../SECURITY.md)                                                  |
| Plugin manifest & API v1–v5 reference                    | [docs/PLUGINS.md](PLUGINS.md)                                                  |
| Build, checks, layout & CI tiers                         | [docs/DEVELOPING.md](DEVELOPING.md)                                            |
| Verification probes & fixture runtime                    | [verify/README.md](../verify/README.md)                                        |
| Versioning policy & releasing                            | [ADR 0003](adr/0003-two-version-numbers.md), [docs/RELEASING.md](RELEASING.md) |

## Notes for anyone working on it

- Positions and sizes are logical pixels everywhere (`scaleFactor`-converted), so
  a HiDPI restore does not drift.
- Panes read from the settings store and load nothing themselves; saves patch the
  store and debounce. That keeps a re-render cheap and stops an unmounted control
  from silently resetting a setting.
- Widgets follow settings through `onSettings(cb)` in `lib.ts`. Never register a
  second `listen("floaty-settings-changed")` in a widget: the cache updater and
  the widget then race, and one of them reads the values from before the change.
- Manual cursor-following drags are used instead of OS-level `startDragging`,
  which swallowed click and double-click sequences and raced the motion loops.
- Window create and close run off the command thread — blocking on main-thread
  dispatch froze the settings UI.

## Known limits

- **Windows only.** The shell verbs, the Recycle Bin, WASAPI loopback and the
  desktop-layer window policy are all Win32, so there is no cross-platform path.
- **Release builds are unsigned** unless you sign them, so SmartScreen warns on
  first run and the installer's publisher is unknown. See [Signing](RELEASING.md#signing-it). The
  _updater_ archives are signed with this project's own key, which is a different thing
  for a different check — see [Releasing an update](RELEASING.md#releasing-an-update).
- **Releases are built for ARM64 and x64, and no update is looked for unless you ask.**
  The feed carries a `windows-aarch64` entry and a `windows-x86_64` one, because the
  updater keys its manifest by the triple of the machine asking
  ([Releasing an update](RELEASING.md#releasing-an-update)); General → **Updates** → _check for
  updates_ is the only request anything makes.
- **The watcher reports names, not contents.** Deliberate: a desktop root is
  usually cloud-synced, where content notifications fire on every write while
  nothing on the desktop depends on a file's contents. Editing a file in place is
  not a desktop change, so nothing has to happen for it.
- **A floatie is drawn by one window, so it is clipped at the screen edge.** An icon
  straddling the boundary between two monitors shows only its half that is on the
  screen it belongs to. Everything is 92px wide, so this only shows for a panel wider
  than the screen it is on.
- **The desktop has a band that belongs to no screen** when the monitors are at
  different scales: Windows reports the second screen's origin in physical px, so in
  the coordinates records are stored in, the primary ends at 1440 and the second
  screen starts at 1920. Nothing lives there — a floatie dropped in it is brought back
  to the nearest screen — and the drag maps per screen, so the gap is never visible.
- **The fullscreen check is a poll, every two seconds.** So the desktop can stay up
  for up to two seconds after a fullscreen app takes over, and comes back just as late
  once it closes.

## Built with AI

Floaty was written with AI coding agents in the loop. The implementation, the
refactors, most of this documentation, and a good deal of the investigation behind
the awkward parts — the Win32 window policy, the visibility repair after a display
wake, the trail arrangement — were produced by agents working from directions, bug
reports and measurements. The decisions were a person's: what Floaty is, what it
does on a real desktop, what was worth measuring and what was allowed to ship.
Agents propose; they do not decide.

Two things follow, and they are worth saying plainly rather than leaving implied:

- **Read it before you trust it.** Generated code can be confidently wrong, and the
  parts that touch Win32, the shell and the Recycle Bin deserve a second pair of
  eyes before you run them on a machine you care about.
- **The license is a license, not a warranty.** Nothing here is certified, and the
  [known limits](#known-limits) above are real limits rather than modesty.

Where this README states a measurement, it came from a test or a probe run against
the running app rather than from an agent's summary. Where it states a rule — the
one `onSettings` registry, the integer coordinates, a saved position being the
truth — the rule is there because breaking it caused a bug, and the bug is in the
commit history.

## License

MIT — see [LICENSE](../LICENSE): use, copy, modify, merge, publish, distribute,
sublicense or sell it, keeping the copyright notice. It comes with no warranty.

---

[<- Back to the README](../README.md)
