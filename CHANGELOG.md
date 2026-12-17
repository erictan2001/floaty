# Changelog

Notable changes to Floaty, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/), and the app version follows
[semantic versioning](https://semver.org/).

The plugin API version is a different number with a policy of its own — see
[Plugins](docs/PLUGINS.md#the-plugin-api-version).

## Unreleased

## 0.4.0 - 2026-12-17

### Added

- **Plugin API 5: `localServices` and `api.localService(name)`.** A plugin can declare up to
  four loopback-only services (`127.0.0.1`, ports `1024–65535`) in `plugin.json`, disclosed in
  the native approval and install dialogs. `api.localService(name)` exposes `request`,
  widget-scoped SSE `stream` (`GET` and `POST`), and `openInBrowser` through Floaty's Rust
  loopback proxy with no redirects, no system proxy, and zero CSP relaxation.

### Changed

- **Plugin API version 5.** This build's surface adds `api.localService` and manifest
  `localServices`. Older members are unchanged, and manifests that say 1, 2, 3 or 4 still load
  with the surface they were written against.

### Fixed

- **New widgets no longer spawn on top of existing icons.** `seed_record_in_store` picks an
  unobstructed grid slot on the primary monitor (`pick_free_spot`) when the default cascade
  position overlaps an existing floatie.
- **File moves and renames refuse to overwrite colliding names atomically.** `placement.rs`
  uses Win32 `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING` and retries with the next free
  numbered name on concurrent collisions.
- **Settings explains why a plugin update needs re-approval.** Plugins paused after an update
  show the newly requested capabilities and a `re-approve plugin` action in **Settings →
  Plugins**.
- **Probe and release-feed resilience.** `verify/runtime.mjs` detects an already-running
  `floaty.exe` or early exit immediately instead of waiting for a 240s timeout, and
  `scripts/verify-updater-feed.mjs` retries transient network and 5xx responses and paginates
  release lookups.
- **Desktop overlay stays visible on Show Desktop and desktop clicks.** Anchors bottom
  overlays above the active Win32 desktop host (`Progman`/`WorkerW`), strips
  minimize/maximize/sysmenu frame bits, and re-anchors on Show Desktop or display changes.
- **Start-on-boot no longer registers debug/fixture builds and auto-repairs stale paths.**
  Debug builds, `target\debug` binaries, and `FLOATY_DATA_DIR` launches leave
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Floaty` untouched, while release
  launches verify and repair stale or unquoted paths.
- **Approved plugins survive Floaty updates and same-privilege plugin updates.** Upgrades
  unchanged legacy `"sha256:"` approvals into versioned capability grants (`sources`,
  `localServices`, `desktopItem`, `author`), runs plugin discovery and reconciliation before
  spawning overlays, and only prompts again on new capabilities, author changes, or downgrades.
- **Security, Win32, concurrency, frontend, and CI hardening.** Enforced plugin command and
  session scope isolation, added path-containment and symlink checks across file/icon/drag/paste
  operations, serialized settings/store/focus/hit-region/updater state transitions, fixed Win32
  subclass/COM/WASAPI/PDH/sleep-recovery edge cases, fixed idle quiet animation, cross-monitor
  pointer drag and Live2D cursor mapping, fixed `verify/palette.mjs` assertion argument order,
  and tightened CI/release workflows.

## 0.3.3 - 2026-12-09

### Fixed

- **Fullscreen presence, multi-monitor palette, and sleep recovery reliability.** Presence
  hiding no longer fights Show Desktop protection or triggers false occlusion repairs while a
  fullscreen app is in front, audio capture pauses/resumes without corrupting widget
  refcounts, the launcher palette opens centered on the pointer's monitor, stacked monitors
  resolve accurately, and overlay rebuilds dispatch cleanly onto the main thread.
- **Redo hotkey conflict, undo/file durability, and desktop parity.** Changed global redo from
  `Ctrl+Shift+Z` to `Ctrl+Alt+Shift+Z`, serialized undo/redo off Tokio workers, made folder
  renames and Explorer drops undoable, added crash recovery for Focus Flow motion settings,
  resolved OneDrive Desktop redirection via `FOLDERID_Desktop`, and prevented Windows reserved
  device names in renames.
- **Widget lifecycle and accessibility fixes.** Fixed Live2D wheel-zoom boundary clamping,
  visualizer `--viz-level` smoothing, clock slot scaling, `n/a` readout for unavailable GPUs,
  sticky-note flush on dispose, ARIA combobox attributes in the launcher, and ARIA labels on
  settings inputs.

### Security

- **Hardened capability boundaries, archives, shortcuts, and root pickers.** Replaced the
  wildcard capability file with per-window manifests, switched `.lnk` creation and plugin ZIP
  extraction from PowerShell to native Win32 COM and pure-Rust ZIP staging with streaming
  SHA-256 verification, gated desktop/Live2D root changes and scans through native folder
  dialogs, allowlisted `floaty_palette_run` and `floaty_undo_checkpoint` server-side,
  expanded SSRF IPv4/IPv6 filtering, and documented proprietary Live2D runtimes in
  `THIRD_PARTY_NOTICES.md`.

## 0.3.2 - 2026-12-04

### Added

- **Plugin API 4: `api.style(id, css)`.** Installs a widget's CSS as a constructed
  stylesheet, which works in the installed build where `style-src 'self'` refuses a
  `<style>` element created by a script. Plugins that append `<style>` are still supported:
  the overlay adopts those styles, so an installed copy keeps its panel.

### Changed

- **Plugin API version 4.** This build's surface adds `api.style`. Version 3's `api.source`
  and the older members are unchanged, and manifests that say 1, 2 or 3 still load with
  the surface they were written against.

## 0.3.1 - 2026-12-02

### Added

- **Scenes.** Save the current layout of the desktop under a name, then apply, update,
  rename or delete it in **Settings → Scenes** or with `> scene <name>`. A scene captures
  places, sizes, overlay layers and pinning only: it never touches notes, files, folders or
  plugin data, skips floaties deleted since it was saved, and applying one is a single undo
  step. Scenes are kept in `floaty-scenes.json`.
- **Command mode in the launcher.** Type `>` for commands — `tidy`, `undo`, `redo`,
  `note <text>`, `scene save <name>`, `scene <name>`, and `focus`. Rows carry a typed action
  built by the backend, so a malformed command cannot call arbitrary IPC.
- **One focus timer shared by every clock.** Start it from a clock or with `> focus`, or
  `> focus <1..180>` for a different length; pause, resume and stop from either. Every
  clock shows the same phase, time and round count. A scene named `Focus` is applied once
  when focus starts, and calm motion (`static`, ratio 0) is applied while focusing and
  handed back at the first break or at stop if you have not changed it yourself.
- **Plugins can read from declared sources.** A plugin lists the addresses it reads in
  `sources` in its `plugin.json`, each with a name and how often it may be fetched.
  `api.source(name)` returns the text, and floaty does the fetch. The approval dialog lists
  every address. Needs plugin API 3; `examples/plugins/zen` shows it.

### Changed

- **Plugin API version 3.** Version 3 added `api.source` and `sources`, and marks the
  `api.settings()` change from 0.2.0: `pet_speed` is no longer carried, and a plugin that read it gets
  `undefined`. Manifests that say 1 or 2 still load with the surface they were written
  against, and the log flags each plugin written against an older number.
- **Installing, approving and removing a plugin are confirmed in native dialogs** that floaty
  raises; the settings window starts them and cannot answer them. Choosing the desktop folder
  on first run is a native folder dialog too.

### Fixed

- **Undo and redo reconcile the top overlay layer.** Undoing a scene apply that moved a
  floatie between the desktop layer and the always-on-top layer now rebuilds the right
  window; before, the wrong overlay window persisted.
- **Applying a scene no longer deletes a size it never captured.** A scene saved before a
  floatie was resized holds no size for it; applying that scene used to remove the live
  `w`/`h`, and now leaves them alone.
- **Scenes status line tells the truth when nothing can be applied.** A scene whose
  floaties are all gone says so instead of "no changes were needed", and a failed apply
  replaces the last success message rather than leaving it on screen.
- **Files dragged from Explorer onto an icon or widget are accepted again.** On Windows
  the page is drawn in windows owned by the WebView2 browser process, and wry's drop
  target sits on a window OLE never reaches from there, so every file drag showed the
  no-entry cursor. The overlay now puts its own drop target on every window it draws in,
  cross-process included, and keeps looking while Chromium's own target settles.
- **Trail placement no longer piles icons at a path end.** The first and last places are
  inset by half an icon when the path ends near a screen edge, so they are not clamped
  inwards while their neighbours stay put. A pair that still actually overlaps — a
  curving path can double back on itself — is moved along its path to a clear place when
  there is one.
- **Tidy lays the icons around every other floatie on the desktop.** Notes, clocks, panels
  and pinned widgets, on either layer, keep their places and are counted as obstacles
  instead of being ignored while icons were stacked underneath them.

### Security

- **The page can no longer change the desktop beyond what the person did.** A launcher is made
  only from a program the app scan found. A file reaches the desktop only when it was dropped or
  pasted. A folder takes only items the desktop holds, and a Live2D model must be in the Live2D
  folder. A save cannot change what a floatie launches. Floaty's windows cannot navigate to
  outside pages or open new windows. Listing a folder no longer widens what the webview may
  read: the static asset scope is `$APPDATA` and `$RESOURCE`.

## 0.3.0 - 2026-10-27

### Added

- **The settings window has a section rail.** General, Desktop, Add, Motion, Plugins and
  Diagnostics replace the wrapping tab row. Add holds the application scan and the folder
  mirror, so there is one place to bring new floaties in.
- **The launcher key is captured, not typed.** Click the keycap under General and press the
  combination: held modifiers preview, Esc cancels, and a bare key is refused because a global
  binding on one key would take it from every application. The Windows key is shown as Win and
  stored as Super.
- **Diagnostics opens on the state that matters.** The presence state is at the top; This app,
  Screens & windows, On disk and Log tail sit behind one-line summaries with their key number.
  Heartbeats are shown against the window they belong to.

### Changed

- A settings refresh keeps the scroll position and waits while a field has focus, so a save no
  longer rebuilds the control under the pointer or jumps the window to the top. Settings,
  floaties and plugins are compared by value before a redraw.
- Plugins are two compact lists, built in and installed, with the install actions in a toolbar
  and no repeated kind badge.
- Plugin trust fingerprints are now SHA-256 (`sha256:<hex>`). Plugins approved under the
  earlier 64-bit hash must be approved again.
- Widget size limits have one owner, the backend table. The grip floor for the visualizer is
  140×70 (was 160×80 in the widget). The trail example's panel is 182 high, matching its floor.

### Fixed

- Plugin trust is tied to the folder that runs: a folder whose name disagrees with its manifest
  id is refused, a fingerprint rejects links, and an overly large archive is refused before
  extraction.
- Launching goes through the shell rather than `cmd`, so a file name cannot inject a command;
  a saved path or a drop is resolved before it is checked against the desktop root.
- Store and settings writes are serialized, keep a last-good backup, and retry a failed write.
  A file that cannot be read is never replaced with defaults.
- Folder sync takes new ids under the store lock and runs one reconcile at a time. A failed
  folder scan keeps its last items, and changing the root takes the old root's floaties off the
  desktop without touching its files.
- The folder watcher rescans only the folders its burst names, reconciles once when a missing
  root returns, and a Live2D scan no longer restarts itself when it finds no models.
- Undo and redo check every disk operation before the first write and roll back a partial
  apply. A drag cancelled by focus loss no longer leaves the session or a folder ghost open.
- Overlay visibility has one owner, the top layer is recognised on every screen, tidy and new
  placements stay on the screen, a failed hit-region sync retries, and widget mounts dispose
  their timers, listeners and sampler claims.
- Sleep recovery runs once, waits for a widget window before respawning it, and revives audio
  and system sampling without adding a client. Icon resolution is single-flight and icon
  writes are serialized, so concurrent resolvers share one file instead of racing into inline
  data URLs.

### Removed

- The unused `tauri-plugin-process` dependency.

## 0.2.4 - 2026-10-26 (untagged; included in 0.3.0)

### Fixed

- **Desktop layer:** Floaty stays below ordinary windows. The overlay is created
  without focus, restored without activation, and every z-order change is forced
  back to the bottom, including the raise Windows sends after activation. The
  drag region follows the tile instead of clearing the whole screen.

## 0.2.3 - 2026-10-07

### Added

- Multi-probe nightly CI workflow that runs the complete test suite and headless probes.

### Fixed

- **Icons:** Image floatie tiles preserve their own picture and aspect ratio (verified with `verify:image-thumbnail`).
- **Monitors:** Display change events debounce until monitor arrangement stabilizes before triggering rearrangements.
- **Trail Plugin:** Stretched slots during mouse interactions no longer overwrite the recorded panel dimensions.

## 0.2.2 - 2026-09-27

### Added

- Headless CDP test fixture runtime (`verify/runtime.mjs`) enabling independent probe execution with mock profiles and isolated data stores.

### Changed

- **Architecture:** Unified placement logic under single ownership model (`src/widgets/placement.ts`).
- **Session Refactor:** Unified session ownership for floatie coordinate calculations, dimensions, and drag gestures (`src/widgets/floatie.ts`).
- **Plugin Contract:** Unified plugin manifest validator ensuring consistency across backend registry and frontend modules.

### Fixed

- Isolated test runs preventing state leakage across probe executions.

## 0.2.1 - 2026-09-24

### Added

- TypeScript unit tests (vitest, `npm test`) over the pure logic in `src/widgets/lib.ts`:
  placement, geometry, the physical-to-virtual mapping, presence.
- A nightly CI tier: the whole `cargo test` suite, the six probes that drive the running
  app, and a real NSIS installer build, on a clean runner.
- Dependabot, for security patches only. Everything else stays pinned.
- A first-run guard: floaty shows the folder it is about to adopt, and what is in it, and
  waits for confirmation. Later root changes warn and proceed.

### Changed

- The app version is written into `package.json`, `src-tauri/tauri.conf.json` and
  `src-tauri/Cargo.toml` at tag time, so `main` always states the last released version.
- The plugin API version is separate from the app version, and changes only when the
  surface a plugin sees changes.
- A plugin API break needs a bump, a line here, and a deprecation window of one release,
  during which a manifest carrying the old number still loads and warns.
- A bad release is withdrawn rather than kill-switched: delete the release and its
  `latest.json` and publish a fixed one. A copy that has not updated fails visibly and
  keeps running the build it has. Installs old enough to predate the stricter updater may
  need one manual reinstall.

### Fixed

- `verify/drag.mjs` no longer merges real files when it runs. It creates its own
  throwaway items and cleans up after itself.
- `test_windows_startup_configuration` no longer writes `StartupDelayInMSec` and
  `WaitForIdleState` into the user's profile.

## 0.2.0 - 2026-09-23

The release that made the desktop every screen, and the first with an updater.

### Added

- **One overlay per screen.** Floaties live on any monitor and can be dragged between
  monitors mid-drag, each screen rendering at its own scale factor. A fullscreen app takes
  only its own screen away, and a floatie is brought back onto a screen that still exists.
- **A launcher palette.** `Ctrl+Alt+Space` opens a search box on the screen the pointer is
  on.
- **Undo and redo**, including the disk moves an undo reverses.
- **Plugins from a `.zip`**, with inspect and uninstall, and an approval step: an
  installed plugin is not loaded until it has been approved, and replacing its files asks
  again.
- **Plugin API version 2** — `notify`, `every`, `after` and `on` for timers and floaty's
  own events. A plugin written against version 1 keeps working.
- **A Diagnostics tab**: the log tail, the monitor inventory, the window positions and the
  heartbeats.
- **Automatic updates**, checked only when you ask.
- **Icons as files**, with a tidy pass, so the desktop mirrors what is in the root folder.
  Files dropped in from outside are picked up too.

### Changed

- Starting floaty with Windows is faster: launch is prioritised and the startup delay is
  gone.
- The README was split into dedicated docs (`docs/CONCEPTS.md` and `docs/WIDGETS.md`, later
  consolidated into [Architecture](docs/ARCHITECTURE.md), plus [Working on Floaty](docs/DEVELOPING.md)).
- `lib.rs` was split into one module per section (9710 lines down to 1324), and the tree
  was made clippy-clean.

### Removed

- **The pet widget has been removed** — a breaking change, and the reason this release is
  0.2.0 rather than 0.1.2. `pet_speed` went with it: it is no longer part of the
  documented `api.settings()` surface, so a plugin that read it stops finding it. That
  break landed with no plugin API bump and no record anywhere; the policy that now
  requires a bump, a line here and a one-release deprecation window is under
  [0.2.1](#021---2026-09-24).

### Fixed

- A widget's whole body stays on the desktop, not just its corner.
- A drag gesture that ends nowhere brings the widget back, and the release places the
  widget before it ends the gesture.
- The palette asks again when it is summoned, so it opens with everything.
- The page listens for the machine's quiet from boot, and a fullscreen app takes only its
  own screen away.
- The icon store stays small: nothing the resolver hands out is inline.

## 0.1.1 - 2026-09-15

### Added

- The MIT license, and a note in the docs that floaty is built with AI assistance.
- An examples README.

### Changed

- The motion settings have one slider per idea.

### Fixed

- The wave animation actually ripples.

## 0.1.0 - 2026-09-15

The first release.

### Added

- **The floating desktop.** Point floaty at a folder and what is in it falls, bounces and
  piles up on the wallpaper: shortcuts launch apps, documents are file icons, subfolders
  are folders. The folder is watched, so a file added, renamed or deleted in Explorer
  appears, moves or vanishes on the desktop with no sync button.
- **Real files.** Dropping one floatie onto another makes a real folder and moves the
  files into it on disk; removal goes to the Recycle Bin; app icons become shortcuts.
- **A merge preview** — dropping an icon squarely on another shows the folder it is about
  to become.
- **Widgets**: sticky notes, a pomodoro clock, a Live2D companion, an audio visualizer and
  a system monitor.
- **A tabbed settings window**, one home per setting, wearing the same panel theme as the
  widgets.
- **A plugin architecture**: built-in and user-installable plugins, enable toggles,
  per-plugin settings, and one source of truth per plugin fact.
- **The trail plugin**, with named save slots, thumbnails, quick save and quick load —
  draw a path and the icons line up along it, and an arrangement survives a restart.
- **A pin-on-top layer** for widgets, and a desktop layer for icons.
- **A switch that starts floaty with Windows.**
- **A release pipeline**: a tag builds and publishes both architectures, building the
  frontend before any Rust step.

### Changed

- GPU use was cut with phased animations; Live2D responsiveness and the settings UI were
  improved alongside it.
- The desktop follows the pointed folder instead of waiting for a sync button.

### Fixed

- A settings edit reaches the widgets it changes, and the log says so.
- The overlay is recovered after sleep, and the store no longer stalls behind it.
- A falling icon lands on the file icons below it instead of through them.
- The settings window is an ordinary window again — minimize, drag, and no duplicate close
  button.
- A slot stretched to catch the mouse is not the widget's place.
