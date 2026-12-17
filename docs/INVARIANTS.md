# Floaty System Invariants

Every section below documents an invariant where past changes entered a fix-then-break loop. Read the section for any subsystem you touch _before_ editing.

---

## Desktop Layer and Z-Order

**Invariant (two-sided band):**

- In normal desktop mode, each `desktop-overlay*` window sits strictly below every visible non-topmost ordinary app window AND strictly above the top-level desktop host (`Progman` on Win 11 24H2+, or the `WorkerW` containing `SHELLDLL_DefView`):
  `z(NormalApp) < z(desktop-overlay) < z(desktop_host)`
- After clicking/activating any widget (note, folder rename, folder expand) and across Show Desktop (`Win+D`, `Shell.Application.ToggleDesktop`, `MinimizeAll`, three-finger swipe down), `desktop-overlay*` remains visible, non-iconic, uncloaked, clickable (`WindowFromPoint` hits Floaty on uncovered tiles), and strictly above `desktop_host`: `z(desktop-overlay) < z(desktop_host)`.

**Historical Failure Modes:**

- `5efb9cb` forced `wp.hwnd_insert_after = HWND_BOTTOM` in `WM_WINDOWPOSCHANGING` and `lower_to_bottom` to prevent clicks from raising the overlay above ordinary apps. On Windows 11, `Progman` is _not_ last in the Z-order (100+ hidden/IME windows sit behind it), so `HWND_BOTTOM` placed `Floaty Desktop` at `z(Progman) + 1` — behind the wallpaper on Show Desktop and right after clicking a folder widget.
- Applying desktop-layer subclass / `GWLP_HWNDPARENT` to ordinary windows (`settings`, manager) broke taskbar buttons, minimize/restore, Alt-Tab, and non-client frames.
- Owning `desktop-overlay` directly to `Progman` instead of `SHELLDLL_DefView` risked cross-process `SetForegroundWindow` stalls with `explorer.exe`.
- Seeding startup records before `spawn_overlay_windows` via `create_record` called `show_widget` while `is_overlay_running` was still `false`, spawning duplicate standalone `widget-note-*` windows.

**Owners:** `src-tauri/src/window_pin.rs` (`desktop_pin::insert_after_above_desktop_host`, `widget_subclass_proc`, `apply_overlay_desktop_pin`), `src-tauri/src/desktop_windows.rs` (`seed_record_in_store`, `is_desktop_layer_label`), `src-tauri/src/lib.rs` (startup seeding order).

**Forbidden Moves:**

- Never pass bare `HWND_BOTTOM` in `WM_WINDOWPOSCHANGING` or `lower_to_bottom` when a desktop host exists; always anchor immediately above `find_desktop_host_hwnd()` skipping `self`, owned windows (e.g. `Default IME`, `MSCTFIME UI`), `host`-owned windows, and peer bottom overlays.
- Never apply `DESKTOP_LAYER_REF` / `BOTTOM_OVERLAY_REF` or `GWLP_HWNDPARENT` to ordinary windows (`settings`, etc.).
- Never add `WS_EX_NOACTIVATE` to `desktop-overlay`: typing in notes and folder rename inputs requires activation.
- Keep `WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX` stripped on overlays so shell minimize-all skips them.
- Never call `create_record` before `spawn_overlay_windows`; use `seed_record_in_store`.

**Required Verification:** `cargo test` in `src-tauri` + live `npm run verify:show-desktop`.

---

## Visibility and Presence

**Invariant:** Desktop-layer window visibility has one Win32 owner path (`hide_window` / `show_without_activating` paired with `PRESENCE_HIDDEN`) so Tauri's cached visibility state never diverges from actual Win32 visibility, and `WM_WINDOWPOSCHANGING` strips `SWP_HIDEWINDOW` _only_ when `!is_presence_hidden(hwnd)`.

**Historical Failure Modes:**

- `0ce19bc`: Mixing raw `ShowWindow(SW_SHOWNOACTIVATE)` with Tauri `window.hide()` caused Tauri's cached `visible=false` to skip hiding overlays for the _second_ fullscreen app.
- `bce8646`: Unconditionally stripping `SWP_HIDEWINDOW` inside `widget_subclass_proc` prevented fullscreen presence hiding from hiding overlays.
- Global fullscreen decision hid secondary monitors when only one monitor had a fullscreen app.

**Owners:** `src-tauri/src/presence.rs`, `src-tauri/src/presence_rules.rs`, `src-tauri/src/window_pin.rs` (`PRESENCE_HIDDEN`, `show_without_activating`, `hide_window`).

**Forbidden Moves:**

- Never call Tauri `window.show()` or `window.hide()` directly on desktop-layer windows; use `show_presence_window` / `hide_presence_window`.
- Keep `SHELL_CLASSES` (`Progman`, `WorkerW`, `Shell_TrayWnd`, `Shell_SecondaryTrayWnd`, Start/Alt-Tab hosts) excluded from fullscreen detection so Show Desktop or taskbar focus never hides overlays.

**Required Verification:** `cargo test` (`presence::tests`) + `npm run verify:presence`.

---

## Store, Records, and Sessions

**Invariant:** `store::with` is the single transactional owner of `WidgetRecord` state with deletion tombstones (`is_dead`); `floatie(rec)` (`src/widgets/floatie.ts`) is the single owner of floatie position and size; widgets subscribe to settings through `onSettings(cb)` in `src/widgets/lib.ts`.

**Historical Failure Modes:**

- Removed or merged floaties reappeared when a closing view flushed stale saves without tombstone checks (`store.is_dead`).
- Registering a second `listen("floaty-settings-changed")` in a widget raced `lib.ts` and read stale cached settings.
- Calling `floaty_save` with stale/empty icon fields downgraded or erased crisp stored icons, or allowed the renderer to mutate desktop-owned `target` / `path` fields (`guard_save`).

**Owners:** `src-tauri/src/store.rs`, `src-tauri/src/commands.rs` (`guard_save`), `src-tauri/src/undo.rs`, `src/widgets/floatie.ts`, `src/widgets/lib.ts` (`onSettings`).

**Forbidden Moves:**

- Never add another `listen("floaty-settings-changed")` listener outside `src/widgets/theme.ts` (re-exported through `src/widgets/lib.ts`).
- Never write UI scaffolding sizes (like open folder panels or modal plugin overlays) into `rec.data` as widget dimensions.
- Never allow `floaty_save` to create or repoint `path` / `target` / unapproved plugin kinds.

**Required Verification:** `npm test` + `cargo test` + `npm run verify:redo`.

---

## Filesystem Root and Safety

**Invariant:** Floaty never reads, creates, renames, moves, merges, or recycles paths outside the user-confirmed `files_root` (except explicitly validated launcher/plugin targets); path IPC commands canonicalize and verify containment before touching disk.

**Historical Failure Modes:**

- Uncanonicalized relative paths, `..` traversal, or unconfirmed `files_root` (`ADR 0004`) risked operating on unintended host files or syncing arbitrary directories at startup.
- Watching file contents rather than directory entries triggered continuous churn on cloud-synced folders (`OneDrive`).

**Owners:** `src-tauri/src/fs_watch.rs`, `src-tauri/src/shell_ops.rs`, `src-tauri/src/desktop_actions.rs`, `src-tauri/src/folders.rs`, `src-tauri/src/settings_store.rs`.

**Forbidden Moves:**

- Never accept raw filesystem paths from the WebView without backend canonicalization + root containment validation (`152236d`).
- Keep watcher filtering on filename/entry add-remove-rename rather than file content modification events.

**Required Verification:** `cargo test` in `src-tauri`.

---

## Plugins and Trust

**Invariant:** Third-party plugins are validated in one backend validator (`plugins::read_plugin`), gated by capability-grant approval (`plugin_trust` + `native_confirm`), and kept in sync with the frontend built-in registry (`scripts/check-plugins.mjs`). Once a plugin is approved, Floaty upgrades and same-privilege plugin updates (`sources`, `localServices`, `desktopItem`, `author`, non-downgrade) remain approved automatically; only unapproved drop-ins, symlinked trees, downgrades, or capability/author escalations prompt again.

**Historical Failure Modes:**

- Built-in kind IDs drifting between `src-tauri/src/plugins.rs` and `src/widgets/plugin.ts` silently broke mounting or palette creation at runtime.
- Navigating overlay/widget WebViews to arbitrary URLs or opening popups bypassed local capability boundaries.
- Changing `folder_fingerprint` framing across Floaty releases without upgrading stored `"sha256:"` approvals or pinning the hash format with golden vectors caused every already-approved plugin to ask for re-approval after updating Floaty.
- Spawning overlay windows before `plugins::install_from` + `migrate_plugin_trust` raced startup manifest queries.

**Owners:** `src-tauri/src/plugins.rs`, `src-tauri/src/plugin_install.rs`, `src-tauri/src/plugin_commands.rs`, `src-tauri/src/settings_store.rs`, `src/widgets/plugin.ts`, `src/widgets/pluginManifest.ts`, `scripts/check-plugins.mjs`.

**Forbidden Moves:**

- Never alter built-in plugin IDs without updating both backend and frontend registries and passing `npm run check:plugins`.
- Never bypass `native_confirm` for unapproved plugins, downgrades, capability escalations (`sources`, `localServices`, `desktopItem`), author changes, or symlinks in `folder_fingerprint`.
- Never change `folder_fingerprint` encoding without breaking the golden-vector stability test intentionally and migrating existing `"sha256:"` approvals in `reconcile_plugin_trust`.
- Never spawn overlay windows before `plugins::install_from` and `migrate_plugin_trust` finish.
- Never auto-upgrade legacy non-`sha256:` (FNV-1a) entries without user confirmation.
- Keep `is_app_url` resolving the configured debug `dev_url` port via `init_dev_server_port` rather than hardcoding `1420`, so fixture probes running on `1421+` work while release navigation guards stay strict.

**Required Verification:** `npm run check:plugins`, `npm run check:examples`, `npm test`, `cargo test`.

---

## Coordinates and Multi-Monitor

**Invariant:** Records store coordinates in **logical pixels** relative to the virtual desktop; Win32 window placement and hit regions (`apply_hit_regions`) convert cleanly into **physical pixels** using each monitor's `scale_factor`. Arrangement changes refit windows immediately and debounce layout moves (`ARRANGEMENT_SETTLE_MS`).

**Historical Failure Modes:**

- Acting on transient display shapes during sleep/wake/fullscreen mode switches permanently scrambled pinned icon coordinates.
- Stale hit rects or clearing hit rects mid-drag swallowed all desktop mouse clicks across the entire screen.
- Rendering across mixed-DPI monitors without per-screen overlays (`spawn_overlay_windows`) distorted widgets on secondary screens.

**Owners:** `src-tauri/src/screens.rs`, `src-tauri/src/arrangement.rs`, `src-tauri/src/drag_commands.rs`, `src/widgets/geometry.ts`, `src/overlay.ts`.

**Forbidden Moves:**

- Never drop `apply_hit_regions(hwnd, &[])` on newly spawned overlays before the first DOM region sync arrives.
- Never persist raw physical Win32 coordinates into `WidgetRecord.x` / `WidgetRecord.y`.

**Required Verification:** `npm test` + `cargo test` + `npm run verify:arrangement` (and `npm run verify:drag` on multi-monitor setups).

---

## Windows Start-on-Boot

**Invariant:** Only release non-isolated Floaty builds (`!cfg!(debug_assertions)`, not under `target\debug`, and no `FLOATY_DATA_DIR` override) may write or delete `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Floaty`. When `start_on_boot` is enabled in a release launch, Floaty reconciles both `StartupApproved\Run` and the exact quoted executable path in `HKCU\...\Run\Floaty`, repairing stale, debug, moved, or unquoted entries automatically.

**Historical Failure Modes:**

- Running a debug build or fixture probe unconditionally called `tauri_plugin_autostart::enable()`, overwriting `HKCU\...\Run\Floaty` with `src-tauri\target\debug\floaty.exe `; at boot that console binary opened a terminal window and hung waiting for `http://localhost:1420`.
- `auto-launch`'s `is_enabled()` only checked key existence + `StartupApproved\Run`, so subsequent release launches never detected or repaired a corrupted/stale `Run` path.

**Owners:** `src-tauri/src/start_on_boot.rs`, `src-tauri/src/settings_store.rs`, `src-tauri/src/lib.rs`.

**Forbidden Moves:**

- Never register or mutate `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` from debug builds, `\target\debug\` executables, or `FLOATY_DATA_DIR` fixture runs.
- Never trust `auto-launch::is_enabled()` alone without comparing the stored `Run` value against the quoted current executable path.

**Required Verification:** `cargo test` (from `src-tauri`).
