# Floaty Architecture

The mental model, domain vocabulary, built-in widgets, Settings layout, window layers, and on-disk files that Floaty is built around. For non-negotiable Win32/state/security rules see [INVARIANTS.md](INVARIANTS.md); for authoring third-party plugins see [PLUGINS.md](PLUGINS.md).

## Vocabulary

Terms that code and documentation share:

- **floatie** — anything Floaty puts on the desktop: an app shortcut, file, folder, or widget. The unit a drag moves and the undo stack records.
- **widget** — a floatie that is not a file on disk (`note`, `clock`, `live2d`, `visualizer`, `sysmon`, or an installed plugin).
- **kind** — the widget type string in `WidgetRecord.kind`, matching the `id` of the built-in or installed plugin that provides it.
- **plugin** — a source of widget kinds. Built-ins live in `src-tauri/src/plugins.rs` and `src/widgets/plugin.ts`; third-party plugins live in `%APPDATA%\com.floaty.app\plugins\<id>\` and are validated by `plugins::read_plugin`.
- **root** — the single folder (`files_root`) Floaty watches and mirrors onto the desktop.
- **record** — everything Floaty persists for one floatie (`id`, `kind`, logical `x`/`y`, and kind-specific `data`).
- **store** — the in-memory record collection (`store::StoreData`) with deletion tombstones, written atomically to `floaty-store.json`.
- **session** — the frontend owner of a floatie's position, size, and active drag gesture (`floatie(rec)` in `src/widgets/floatie.ts`).
- **placement** — the stateless layout policy (`src/widgets/placement.ts`) for initial placement, overlap avoidance, and Tidy.
- **overlay** — a transparent, full-screen, click-through desktop-layer window, one per monitor (`desktop-overlay*`, plus `top-overlay*` when anything is pinned on top).
- **arrangement** — the combined virtual monitor rectangle; display changes refit overlays immediately and wait for the arrangement to settle (`ARRANGEMENT_SETTLE_MS`) before rearranging floaties.
- **displaced** — a floatie's previous position saved when an arrangement change forces it onto another screen, restored if the original arrangement returns before the user moves it.
- **presence** — per-screen fullscreen hiding and machine-wide idle quiet state (`presence.rs`, `presence_rules.rs`).
- **scene** — a named snapshot of layout presentation (positions, sizes, layer, pinned/arranged flags) stored in `floaty-scenes.json`.
- **focus session** — the single in-memory pomodoro session shared by every clock and the launcher (`focus.rs`).
- **approval / native approval** — the user's explicit confirmation in a Rust-raised native dialog before an installed plugin runs, recorded as a capability grant (`plugin_trust`); see [SECURITY.md](../SECURITY.md#plugin-threat-model).
- **plugin source / local service** — declared HTTPS `sources` (API 3+) and loopback-only `localServices` (API 5) proxied by Rust; see [PLUGINS.md](PLUGINS.md).

## Desktop folder, motion, and shortcuts

### The desktop is a folder

`files_root` is the single source of truth. Every desktop item mirrors an entry in it:

- A recursive `ReadDirectoryChangesW` watcher (`src-tauri/src/fs_watch.rs`) listens for filename/entry create, rename, and delete events only (ignoring file content writes that churn on cloud-synced folders), debounced at 700 ms quiet / 2.5 s max. Buffer overflows trigger a full reconcile.
- Removal is guarded: records leave the desktop only for direct children of the root and only when the directory read succeeded completely.
- Grouping drops creates a real folder in `files_root` and moves files in (writing `.lnk` shortcuts for programs); ungrouping moves items back out. Operations refuse paths outside `files_root`.
- Captions hide `.lnk` extensions on app launchers while preserving extensions on loose files; tooltips and Settings still show the real name.

### Motion and clicks

Motion settings live in **Settings → Motion** and fan out live through the single `onSettings` registry in `src/widgets/theme.ts`:

| Setting                        | What it does                                                                                       |
| ------------------------------ | -------------------------------------------------------------------------------------------------- |
| `gravity`, `bounce`            | how an icon falls and settles                                                                      |
| `float_amplitude`              | how far a resting icon rises, in px — the same travel in every mode                                |
| `float_period`                 | seconds per bob, in every mode                                                                     |
| `float_spread`                 | wave only: how much of the cycle separates one icon from the next                                  |
| `animated_ratio`               | percentage of icons that float at all; the rest sit still                                          |
| `animation_mode`               | `wave` (ripple across icons), `sync` (all together), `gentle` (slow continuous drift), or `static` |
| `single_click`, `double_click` | `drop` / `hop` / `nothing`, and `launch` / `drop` / `nothing`                                      |

### Launcher, tidy, and global shortcuts

- **Launcher palette** (`Ctrl+Alt+Space` by default, configurable in **Settings → General**, also reachable via Tray → **Search…**): opens on the monitor under the cursor and searches scanned apps, files in `files_root`, and active floaties. Typing `>` enters command mode (`tidy`, `undo`, `redo`, `note <text>`, `scene save <name>`, `scene <name>`, `focus…`); the backend constructs typed actions so the page cannot invoke arbitrary IPC.
- **Tidy the desktop** (**Settings → General** or `> tidy`): aligns icons onto a grid around widgets/panels; pinned items keep their places while unpinned items stack up from the floor.
- **Undo / Redo / Paste** (`Ctrl+Alt+Z`, `Ctrl+Alt+Shift+Z`, `Ctrl+Alt+V`): global OS hotkeys (because desktop overlays never steal focus). Undo and redo hold the last 16 in-memory session changes, including disk moves and Recycle Bin restores; `Ctrl+Alt+V` pastes files/folders from the Windows clipboard into `files_root` at the cursor (`exchange.rs`).
- Right-click any floatie for its context menu (file shell verbs, rename, pin on top, remove).

## Scenes and Focus Flow

- **Scenes** (**Settings → Scenes** or `> scene <name>`): capture presentation only (position, size if resized, overlay layer, pinned/arranged flags). Applying a scene never overwrites note text, files, folders, or plugin data, skips deleted floaties without resurrecting them, and pushes a single undo step.
- **Focus Flow** (clocks or `> focus [minutes]`, `> focus pause`, `> focus stop`): one Rust-owned pomodoro session shared by every clock. Starting focus applies a scene named `Focus` once if present and switches desktop motion to `static` / `0%`, restoring prior motion settings on the first break or stop (unless you edited them manually) with crash recovery via `floaty-focus-motion.json`.

## Built-in widgets

Built-in kinds declared in `src-tauri/src/plugins.rs` and mounted in `src/widgets/`:

| Kind         | What it is                                                          |
| ------------ | ------------------------------------------------------------------- |
| `note`       | sticky note, drag anywhere, text autosaves (flushes on dispose)     |
| `clock`      | clock plus the shared Focus Flow pomodoro timer                     |
| `app`        | gravity launcher for an application; icons group into folders       |
| `file`       | loose file in `files_root`; double-click opens with its default app |
| `folder`     | group of launchers/files; click to expand into a launch grid        |
| `live2d`     | animated Live2D companion (Pixi + Cubism 2/3/4)                     |
| `visualizer` | spectrum bars for system audio (WASAPI loopback, not the mic)       |
| `sysmon`     | CPU, 3D GPU, and RAM load with a scrolling graph                    |

Three worked third-party examples live in [`examples/plugins/`](../examples/plugins/README.md): `countdown`, `trail`, and `zen`. For installing, approving, and authoring plugins see [PLUGINS.md](PLUGINS.md) and [SECURITY.md](../SECURITY.md#plugin-threat-model). Disabling any plugin closes its widgets while keeping their records.

## Settings window

Tray menu items: **Search…**, **Settings**, and **Quit**. Each Settings section is routed by URL hash:

| Section     | Hash            | Holds                                                                                                                                             |
| ----------- | --------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| General     | `#/general`     | stay on desktop, start with Windows, ask before removing, fullscreen hide, idle quiet & minutes, launcher key, tidy, undo/redo, check for updates |
| Scenes      | `#/scenes`      | saved desktop layouts: save, apply, update, rename, delete                                                                                        |
| Desktop     | `#/desktop`     | active floaties, removal, quick add                                                                                                               |
| Add         | `#/add`         | scan and float applications, root folder picker, manual sync, and root contents                                                                   |
| Motion      | `#/motion`      | [Motion and clicks](#motion-and-clicks) settings                                                                                                  |
| Plugins     | `#/plugins`     | built-in and installed plugins, enable toggles, per-plugin settings, install/rescan/approval                                                      |
| Diagnostics | `#/diagnostics` | live presence status, app info, monitors & windows, disk footprint, and log tail                                                                  |

## Windows, layers, and multi-monitor

- `desktop-overlay` / `desktop-overlay-<n>` — one transparent bottom-layer window per monitor holding unpinned floaties, anchored strictly below ordinary apps and strictly above the desktop host (`Progman` / `WorkerW`) with Win32 hit-region click-through (`window_pin.rs`).
- `top-overlay` / `top-overlay-<n>` — spawned per monitor only while at least one floatie is pinned on top.
- `settings`, `palette`, `manager`, and `widget-<id>` — ordinary windows (`manager` is a hidden lifetime anchor carrying display/power listeners; `widget-<id>` supports standalone widget windows).

Each monitor renders at its own DPI scale; dragging a floatie across a monitor seam hands it seamlessly to the destination overlay.

## Data files and startup

All persisted state lives under `%APPDATA%\com.floaty.app\` (overridable with `FLOATY_DATA_DIR` for isolated probes):

| Path                       | Contents                                                                                    |
| -------------------------- | ------------------------------------------------------------------------------------------- |
| `floaty-store.json`        | widget records (`id`, `kind`, logical `x`/`y`, `data`) with `.bak` last-good backup         |
| `icons\`                   | content-addressed PNG icon cache referenced via `asset://` URLs (sweeps unreferenced files) |
| `floaty-settings.json`     | global settings and plugin capability grants (`plugin_trust`) with `.bak` backup            |
| `floaty-scenes.json`       | saved layout scenes                                                                         |
| `floaty-focus-motion.json` | temporary crash-recovery snapshot while Focus Flow is active (removed on break/stop)        |
| `plugins\`                 | installed third-party plugins                                                               |
| `floaty.log`               | rotating backend + forwarded frontend log (`.1`–`.3`)                                       |

- **Single instance:** `tauri-plugin-single-instance` ensures only one process owns the store; a second launch raises Settings and exits.
- **Start with Windows:** release non-isolated builds reconcile `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Floaty` (`start_on_boot.rs`); debug and `FLOATY_DATA_DIR` runs never touch the registry.

## Outside requests

Floaty makes network requests only for:

1. Manual update checks (**Settings → General → check for updates**).
2. HTTPS `sources` declared in an approved plugin's manifest (Plugin API 3+, SSRF-filtered in `plugin_source.rs`).
3. Loopback-only `localServices` (`127.0.0.1`, ports `1024–65535`) declared in an approved plugin's manifest (Plugin API 5, proxied in `plugin_local.rs` with no redirects or system proxy).

There is no telemetry, crash reporting, or account system.
