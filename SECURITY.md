# Security Policy

Floaty takes the security and safety of user systems seriously. Floaty has direct integration with the Windows Shell, manipulates desktop files, captures system audio via WASAPI loopback, and executes third-party JavaScript plugins.

## Supported Versions

Security fixes are released for the latest published version of Floaty:

| Version | Supported          |
| ------- | ------------------ |
| 0.3.x   | :white_check_mark: |
| < 0.3.0 | :x:                |

## Reporting a Vulnerability

If you discover a security vulnerability in Floaty, **please do not report it in a public GitHub issue.**

Instead, please report security issues via one of the following methods:

1. **GitHub Security Advisories (Recommended):** Use the "Report a vulnerability" button under the **Security** tab of the Floaty GitHub repository.
2. **Private Communication:** Contact the maintainer directly through their GitHub profile or security contact.

### What to Include

Please provide:

- A description of the vulnerability and its potential impact.
- Step-by-step instructions or proof-of-concept code to reproduce the issue.
- Details of your environment (Windows version, Floaty version, multi-monitor configuration).
- Any proposed mitigations or fixes, if available.

### Response Timeline

- **Initial Acknowledgement:** Within 48 hours.
- **Assessment & Triage:** Within 5 business days.
- **Fix & Disclosure:** Fixes will be prepared in private and released in a coordinated update.

## Security Architecture & Invariants

When contributing or auditing code, keep the following security properties in mind:

- **Desktop Isolation:** Floaty must only manipulate files located within the configured `files_root` or the user's Desktop folder. Deletions must go to the Recycle Bin rather than permanently deleting without user confirmation.
- **Plugin Approvals:** Third-party plugins must be fingerprinted and explicitly approved by the user before execution.
- **Updater Integrity:** The automatic updater enforces Minisign cryptographic signature verification using the embedded public key before applying any update bundle.

## Plugin Threat Model

A third-party plugin is code that runs with floaty's access. Approval records what the user read. It does not limit what the code does. The points below were checked against the source; anything not verified is marked as such.

### What plugin JavaScript can reach

- **Its own widget DOM.** The module is imported into every window that draws or configures it: the overlay (`desktop-overlay` / `top-overlay`) in overlay mode, `widget-<id>` in per-window mode (`spawn_widget`), and the settings window (`renderSettings`, `renderWidgetControls`). It shares that page's JavaScript realm.
- **IPC and per-window capabilities.** Capabilities are split by window label (`capabilities/overlay.json`, `capabilities/settings.json`, `capabilities/palette.json`, `capabilities/widget.json`, `capabilities/manager.json`) instead of a single wildcard capability file. `createScopedPluginApi` (`src/widgets/plugin.ts`) still filters the plugin's `api.invoke` helper to `ALLOWED_PLUGIN_COMMANDS` as a defense-in-depth guard inside shared webview realms.
- **Files.** The static asset protocol scope in `tauri.conf.json` is `$APPDATA` and `$RESOURCE`. Floaty adds the folders it is pointed at (the desktop folder and the Live2D folder) at runtime; listing a folder adds nothing. The CSP allows `asset:` in `connect-src`, so a plugin can read files in that scope by fetching their asset URL.
- **Network.** The CSP has no `https:` or `http://127.0.0.1` source in `script-src` or `connect-src`, so pages cannot fetch arbitrary addresses directly. Floaty's own outside requests are the update check (triggered from Settings) and a plugin's declared `sources`, which Rust fetches only over HTTPS port 443 after DNS resolution filtering private/loopback/link-local IPv4 and IPv6 addresses (`src-tauri/src/plugin_source.rs`). Under Plugin API 5, plugins may also declare loopback-only `localServices` (`127.0.0.1`, ports `1024–65535`), proxied in Rust with redirects and system proxies disabled (`src-tauri/src/plugin_local.rs`).
- **Guards on commands that change the desktop.** Install, approve, remove, and picking desktop/Live2D roots all confirm through native dialogs (`floaty_pick_root`, `floaty_pick_live2d_root`, `floaty_install_plugin`, `floaty_plugin_trust`, `floaty_uninstall_plugin`). `floaty_set_settings`, `floaty_root_guard`, `floaty_sync_files`, and `floaty_scan_models` accept only paths matching the stored root or a dialog-picked path. Clipboard paste (`clipboard_paste_at`) is internal to the Rust global hotkey, `floaty_palette_run` accepts only hits returned by the last backend search, `floaty_undo_checkpoint` snapshots existing backend store records by ID, `save` locks `folder` paths and approved widget kinds, and windows cannot navigate to external origins.

### Approval is a trust grant, not a sandbox

- An installed plugin is not imported until it is trusted (`plugin_approved` in `plugin_commands.rs`, `loadPlugins` in `plugin.ts`). Built-ins are always trusted.
- Approving stores a capability grant in `settings.plugin_trust[id]` containing the plugin's SHA-256 folder fingerprint (`sha256:<hex>`), version, author, and declared capabilities (`sources`, `localServices`, `desktopItem`). Unchanged legacy `sha256:<hex>` entries from earlier releases are automatically migrated into grants on discovery; approvals recorded under the pre-0.3.0 64-bit FNV format no longer match and must be approved again. Approval shows what the user agreed to run; it does not sandbox the plugin's JavaScript.
- Installing from a `.zip` is the approval: the install dialog shows what the archive holds, including declared sources and local services. A folder dropped in by hand stays unapproved until you press the Plugins tab button and answer the native dialog that shows what it is and may reach.
- `plugin_trust` is part of floaty's settings in the app-data folder, which your user account can write. Anything that can write that file can add an approval.

### What invalidates approval

- Requesting any new capability (`sources` entry, `localServices` entry, or `desktopItem` declaration).
- Changing the plugin's `author` or downgrading its `version`.
- Modifying files in the plugin folder without bumping the version (same-version tampering fails the SHA-256 fingerprint check).
- Replacing a plugin file or folder with a symlink or junction (fingerprinting refuses links).
- Unapproving or uninstalling the plugin.
- Same-privilege forward updates (matching author, higher version, no new capabilities) remain approved without prompting again.
- The check runs when the plugin list is built (startup, rescan, install/trust changes), so the next window load or rescan applies it. Running plugin instances are not hot-reloaded until the window reloads.

### What to install

- **Do:** read the whole folder before approving, including `index.js`. Install only from authors you trust, and review any newly requested capabilities when re-approving an update.
- **Don't:** install an archive or folder from a source you cannot identify. Don't approve a folder you did not put there. Don't assume an approval covers code you have not read.
- A plugin can read files in the asset scope above, including your desktop root and Live2D folder, and can call the commands in the allowlist. Install it only if you would trust it with that.
