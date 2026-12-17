# Plugins reach the internet through declared sources, and the desktop answers only to the person

Until now a page could say yes for the person. Install, approve and remove were confirmed by
dialogs the settings page raised itself, so page code could skip the question. The first-run
folder was whatever path the page sent, and the desktop's commands took paths, addresses and
launch targets from the page as they came. A plugin that needed the internet had nowhere to
declare it.

Three decisions follow.

- A plugin reaches the internet only at addresses its manifest declares under `sources` and reads
  with `api.source(name)`. The page names a source; Rust fetches the address the manifest wrote,
  under the rules in [PLUGINS.md](../PLUGINS.md). The page never supplies an address. Sources are
  public `https` domain names; local-network addresses are refused until someone decides otherwise.
- The questions that take a person's click are asked in native dialogs that the backend raises:
  install, approve, remove, and the first-run folder. What the dialog shows is read by the code that
  would act on it, and the action is refused if the files changed while the dialog was open.
- The commands that change the desktop take only what the desktop holds. Launchers come from the app
  scan; files arrive by a drop or a paste; folder items, Live2D models and launch targets must be the
  desktop's own; a save cannot change what a floatie launches.

Plugin API version 3 carries `sources` and the `api.settings()` change from 0.2.0. Manifests that say
1 or 2 keep the surface they were written against.

## Consequences

- A plugin cannot reach an address its manifest did not declare, and the approval lists them all.
  What it can send out is the fixed address and the time it asked.
- Three commands still take the page's word and this decision does not close them:
  `floaty_set_settings` can change the desktop folder without a dialog, any local page can paste the
  clipboard onto the desktop, and `floaty_root_guard` names the contents of any folder. SECURITY.md
  lists them.
- The request-path check (F0: whether WebRTC, DNS prefetch or preconnect can reach the network from
  a WebView2 page) has not been run. Shipping waits for it.

## Later updates

- In `0.3.3`, the three remaining page-trust gaps listed above were closed: `floaty_set_settings`
  and `floaty_root_guard` accept only the stored root or a dialog-picked path (`floaty_pick_root` /
  `floaty_pick_live2d_root`), and clipboard paste (`clipboard_paste_at`) is internal to the Rust
  global hotkey.
- Plugin API version 5 subsequently added loopback-only `localServices` (`127.0.0.1`, ports
  `1024–65535`), disclosed in the same native approval dialog and proxied in Rust (`plugin_local.rs`).
