# Floaty Agent Instructions

Floaty is a Windows desktop overlay and widget host (Tauri v2 + Rust Win32 + TypeScript). Changes repeatedly regress here when a fix satisfies one side of a Win32 or state invariant and silently breaks the other side. Follow this discipline on every task.

## Workflow on Every Task

1. **Inspect `git status` first.** Preserve any pre-existing uncommitted work outside your scope; keep edits strictly scoped.
2. **Reproduce red before editing.** Capture a failing Rust/Vitest test or an empirical live desktop probe output against an isolated `Fixture` (`FLOATY_DATA_DIR`).
3. **Check invariants before changing code.** Read the matching section in [`docs/INVARIANTS.md`](docs/INVARIANTS.md) before touching any invariant-bearing subsystem.
4. **Fix root causes with single owners.** Keep one source of truth for state, listeners, validators, and Win32 window ownership. Check _both_ sides of any two-sided invariant rather than patching only the reported symptom.
5. **Lock fixes with regression checks.** Add or extend a unit test (`cargo test` / `vitest`) or a live desktop probe in `verify/*.mjs` when Win32 / WebView2 / focus behavior is involved — pure unit tests cannot verify Win32 Z-order or Show Desktop.
6. **Verify everything before reporting done.** Never weaken an assertion, skip a failing test, or bypass a gate. Report only commands actually run after your final edit.

## Hard Guardrails

- **Never mutate the user's live desktop or `%APPDATA%\com.floaty.app` in tests or probes.** Always use an isolated `Fixture` / `FLOATY_DATA_DIR` and clean up temporary directories and spawned windows on exit.
- **Never commit, push, or bump versions unless explicitly requested.**
- **Build frontend before Rust compilation** when `dist/` is missing or frontend files changed (`tauri::generate_context!()` panics without `dist/`).

## Subsystem Routing (Progressive Disclosure)

Read the linked invariant section and run the paired verification when touching that subsystem:

| Subsystem & key files                                                                                         | Invariant spec                                                                                         | Mandatory extra verification                        |
| ------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------ | --------------------------------------------------- |
| Win32 pinning, Z-order, Show Desktop (`window_pin.rs`, `desktop_windows.rs`, `sleep_resume.rs`, `overlay.ts`) | [`docs/INVARIANTS.md#desktop-layer-and-z-order`](docs/INVARIANTS.md#desktop-layer-and-z-order)         | `npm run verify:show-desktop`                       |
| Fullscreen & idle visibility (`presence.rs`, `presence_rules.rs`)                                             | [`docs/INVARIANTS.md#visibility-and-presence`](docs/INVARIANTS.md#visibility-and-presence)             | `npm run verify:presence`                           |
| Store, records, undo, floatie sessions (`store.rs`, `commands.rs`, `undo.rs`, `src/widgets/floatie.ts`)       | [`docs/INVARIANTS.md#store-records-and-sessions`](docs/INVARIANTS.md#store-records-and-sessions)       | `npm run verify:redo`                               |
| Filesystem root, watcher, shell ops (`fs_watch.rs`, `shell_ops.rs`, `desktop_actions.rs`, `folders.rs`)       | [`docs/INVARIANTS.md#filesystem-root-and-safety`](docs/INVARIANTS.md#filesystem-root-and-safety)       | `cargo test` (from `src-tauri`)                     |
| Plugins, trust, manifests (`plugins.rs`, `plugin_*.rs`, `src/widgets/plugin*.ts`)                             | [`docs/INVARIANTS.md#plugins-and-trust`](docs/INVARIANTS.md#plugins-and-trust)                         | `npm run check:plugins`                             |
| Multi-monitor coordinates & arrangement (`screens.rs`, `arrangement.rs`, `drag_commands.rs`)                  | [`docs/INVARIANTS.md#coordinates-and-multi-monitor`](docs/INVARIANTS.md#coordinates-and-multi-monitor) | `npm run verify:arrangement`, `npm run verify:drag` |
| Settings UI & launcher palette (`src/settings/**`, `palette.rs`, `src/widgets/palette*`)                      | [`docs/DEVELOPING.md`](docs/DEVELOPING.md)                                                             | `npm run verify:panes`, `npm run verify:palette`    |

Reference pointers: domain vocabulary in [`CONTEXT.md`](CONTEXT.md); build, architecture, and checks in [`docs/DEVELOPING.md`](docs/DEVELOPING.md); probe harness rules in [`verify/README.md`](verify/README.md).

## Standard Local Verification Gate

Run in PowerShell (chain with `;` and inspect `$LASTEXITCODE`):

- `npm run lint` (`format:check`, `check:plugins`, `check:version`, `tsc --noEmit`)
- `npm test` (Vitest)
- `npm run build`
- In `src-tauri`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`
- Plus every subsystem probe triggered by the table above (`npm run verify:show-desktop`, etc.). Note that a running Floaty locks `floaty.exe` and occupies port `9222` — close it before running Cargo tests or fixture probes.
