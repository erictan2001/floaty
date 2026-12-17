# Plugins

A plugin is a widget kind: a launcher, a note, a clock, a live companion, or
whatever you write. Floaty ships eight of them, and it loads more from a folder on
disk — so you can install one somebody else wrote, or ship your own, without
touching floaty's source.

- **Installing a plugin:** [drop a folder in and press rescan](#installing-a-plugin)
- **Writing a plugin (no floaty source needed):** [the plugin format](#writing-a-plugin)
- **Writing a built-in plugin (floaty contributor):** [the two halves](#built-in-plugins)

## The two halves

Every widget kind is described in two places, split by _who needs the fact_:

|           | Backend — `src-tauri/src/plugins.rs`                                                                                                                                                                                               | Frontend — `src/widgets/<name>.ts`                     |
| --------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------ |
| owns      | identity (`id`, `name`, `description`), geometry (`default_size`, `resizable`, the per-record clamp), the data a fresh widget starts with, the quick-add label, layout priority, and whether the kind stands for something on disk | behaviour: `mount`, `describe`, optional settings rows |
| needed by | the store, the hit rects, `floaty_plugins` (the manifest)                                                                                                                                                                          | the windows that draw the widget                       |

The frontend reads the backend's half from the manifest (`src/widgets/pluginManifest.ts`),
so the numbers and names exist once. For built-ins that is a compile-time table;
for installed plugins it is a `plugin.json` that floaty reads at startup. Both end
up in the same manifest and behave identically — installed plugins are data, not
a special case.

## Installing a plugin

**From a `.zip`** — the usual way to receive one:

1. Settings → **Plugins** → **install .zip…** and pick the archive.
2. Floaty unpacks it into a scratch folder, checks that it _is_ a plugin (one
   `plugin.json`, a valid id that does not clash with a built-in, an entry file
   inside the folder), and only then moves it into
   `%APPDATA%\com.floaty.app\plugins\<id>`. Both windows reload and the plugin
   is in the list.
3. Floaty reads the archive _first_ and says what it is before writing anything:
   the id, name, version, author, how many files and bytes, which plugin api it
   was written against, and — when you already have that plugin — both versions
   and whether this is an upgrade, a downgrade or the same version again, and every
   address the plugin may fetch. Only then does it ask, in a native dialog that the
   settings window cannot answer for you.
4. Replacing moves the installed copy aside first and drops it once the new one is
   in place, so a failure halfway through leaves you with the plugin you had.

The archive may hold the plugin folder (`countdown/plugin.json`, which is what
zipping a folder gives you) or its files at the top level. A zip that is not a
plugin, is not a zip at all, or holds several plugins is refused by name, with the
reason, _before_ anything is written to the plugins folder.

**Updating** a plugin is installing it again: the same button, the same archive,
and the confirm says `replaces the installed v1.0.0 — upgrade`. A downgrade is
called out in those words rather than installed quietly, because an older archive
is usually the wrong file.

**Removing** one is the `remove plugin` button on its card: the plugin's folder
goes to the Recycle Bin (recoverable, like every other removal in floaty), and its
floaties on the desktop go with it — a record whose kind is no longer in the
manifest would be drawn by a build that has no idea what it is. The native dialog says
how many floaties that is before you answer.

**By hand** — the same thing, one folder at a time:

1. Open floaty's settings → **Plugins** → **open plugin folder**. That is
   `%APPDATA%\com.floaty.app\plugins`.
2. Put the plugin's folder there, so you have
   `…\plugins\countdown\plugin.json` and `…\plugins\countdown\index.js`.
3. Press **rescan**.

A folder floaty cannot use is named in settings under the buttons, with the
reason — a broken plugin never takes the desktop down with it. The plugins folder
is read at startup, on rescan, and after an install.

**Plugins are trusted code.** They run inside floaty's windows with the same
access floaty has. There is no sandbox and no marketplace: read a plugin before
you install it, exactly as you would a browser extension. Installing a `.zip`
changes nothing about that — it is a copy with the checks above, not a review.

**Installing is approving.** An installed plugin is not loaded at all until it has
been approved in the native dialog. Install from a `.zip` and the dialog is the
approval — it shows the name, the author, the version, the size, the plugin api
version, what it replaces, every external `sources` address it may fetch, and every
local `localServices` endpoint it may reach. A folder dropped into the plugins
directory by hand is listed in **Plugins** with an _approve plugin_ button, and nothing
happens until you press it and answer the native dialog.

Approval records a capability grant (`sources`, `localServices`, `desktopItem`, and
`author`) rather than invalidating on every file edit: Floaty updates and
same-privilege plugin updates stay approved automatically. Updates that request new
`sources`, new `localServices`, `desktopItem` access, change `author`, or downgrade via
`.zip` require re-approval, and **Plugins** lists the newly requested permissions before
you re-approve. Symlinked plugin folders and invalid manifests remain refused.

## Writing a plugin

Two files. No build step, no dependencies, no floaty source.

```text
%APPDATA%\com.floaty.app\plugins\countdown\
  plugin.json     what the desktop needs to know about the widget
  index.js        the widget itself (an ES module)
```

### `plugin.json`

```json
{
  "id": "countdown",
  "name": "Countdown",
  "description": "Counts down to a date you pick.",
  "version": "1.0.0",
  "author": "you",
  "apiVersion": 1,
  "entry": "index.js",
  "size": { "w": 240, "h": 140 },
  "resizable": true,
  "minSize": { "w": 170, "h": 96 },
  "maxSize": { "w": 620, "h": 400 },
  "defaultData": { "target": "" },
  "addLabel": "+ countdown",
  "layoutPriority": 6
}
```

| Field                | Required | Meaning                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| -------------------- | -------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `id`                 | yes      | Unique kind name: 2–32 chars of `a-z`, `0-9`, `-`, `_`. Must not clash with a built-in (`note`, `clock`, `app`, `file`, `folder`, `live2d`, `visualizer`, `sysmon`). Widget records are named `<id>-<n>`.                                                                                                                                                                                                                                                                                                              |
| `name`               | yes      | Shown in the settings list.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `description`        | no       | Shown under the name.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `version`, `author`  | no       | Shown in the settings list.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `apiVersion`         | yes      | `1`, `2`, `3`, `4` or `5` on this build. The format is additive: 2 adds `notify`, `every`, `after` and `on` to the widget api, 3 adds `api.source` and `sources`, 4 adds `api.style`, and 5 adds `api.localService` and `localServices` (see the sections below). A manifest that says an older number gets the surface it was written against, and everything else works unchanged. A number _newer_ than the build understands is refused, with the range it does speak.                                             |
| `entry`              | no       | Module file, default `index.js`. Must stay inside the plugin folder.                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `size`               | yes      | Size a fresh widget gets, in logical pixels (60–4000).                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `resizable`          | no       | `true` lets the user drag a size grip; `false` pins it to `size`.                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `minSize`, `maxSize` | no       | Clamp for a resizable widget (defaults 80×60 … 2000×2000).                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `defaultData`        | no       | The `data` a new widget record starts with (an object, yours to use).                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `addLabel`           | no       | Button text in **+ New floatie** (`"+ countdown"`). Omit for no button.                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `layoutPriority`     | no       | Where the desktop layout puts it, lower first. Built-ins: live2d 1, note 2, clock 3, visualizer/sysmon 5, icon grid 10.                                                                                                                                                                                                                                                                                                                                                                                                |
| `desktopItem`        | no       | Only for a widget that stands for a real file: `{ "pathKey": "target", "noun": "… floatie", "group": false }` gives it the shell verbs and a Recycle Bin delete. Such items are mirrored from the root folder, so they follow the disk (see [the desktop as a mirror](#desktop-items)) — and group them and the real files move into a new folder in the root, an app getting a shortcut written instead of having its program moved. Label them with `api.displayName(name)` so a caption reads `Arc`, not `Arc.lnk`. |
| `sources`            | no       | The addresses the plugin may read, for `api.source(name)`: a list of `{ "name", "url", "every" }`. `name` is 1–32 of `a-z`, `0-9`, `-` and `_`. `url` is an `https` address on a domain name (no IP address, no `localhost`, no port but 443, no user name, no fragment), 2048 characters at most. `every` is how often it may be fetched, in whole seconds (60–86400). At most 8, and only with `"apiVersion": 3` or newer.                                                                                           |
| `localServices`      | no       | Loopback-only (`127.0.0.1`) services on this machine for `api.localService(name)`: a list of `{ "name", "port" }`. `name` is 1–32 of `a-z`, `0-9`, `-` and `_` (unique within the plugin). `port` is a whole number in `1024–65535`. At most 4, and only with `"apiVersion": 5`. Shown in the native approval dialog before the plugin runs.                                                                                                                                                                           |

### `index.js`

Export a default object. `mount` is the only required member.

```js
export default {
  // root: an empty container sized like the widget. id: this widget's record id.
  // api: the supported surface for talking to floaty (table below).
  async mount(root, id, api) {
    const rec = await api.record.load(id);
    const box = document.createElement("div");
    box.textContent = `hello from ${id}`;
    box.style.width = "100%";
    box.style.height = "100%";
    box.style.display = "grid";
    box.style.placeItems = "center";
    box.style.color = "#fff";
    root.append(box);

    api.enableDrag(box, rec); // drag the widget by `box`, position saved
    api.addPinMenu(box, () => rec); // right-click menu with the standard rows
    api.log(`${id} mounted`); // goes to floaty.log
  },

  // one line next to the id in settings (optional)
  describe(rec) {
    return "a short summary";
  },

  // extra controls in the widget's card in the settings window's Desktop section
  // (optional — the delete button is passed so you can slot yours in front of it)
  renderWidgetControls(card, rec, ctx, deleteBtn) {
    // ctx.safe("label", () => api.invoke(...)), ctx.refreshWidgets(), ctx.showError(msg)
  },

  // extra rows under the plugin's card in the settings window's Plugins section
  renderSettings(card, ctx) {
    // ctx.getSettings(), ctx.getSharedRow("gravity"), ctx.updateSettings(patch),
    // ctx.safe(...), ctx.showError(...), ctx.refreshWidgets()
  },
};
```

Settings live in one of two places, and a plugin's own card is for settings only
_it_ has (a visualizer's gain, the folder it scans). A setting that
applies to every desktop item — gravity, bounce, the float parameters, click
behaviour — belongs in the **Motion section**, which is where the built-ins keep
theirs. `ctx.getSharedRow(name)` still hands you a row bound to one of those
names (`gravity`, `bounce`, …) if you want it in your own card too; it returns
a fresh row each call, and `undefined` for a name this build does not have.

To follow a setting while the widget is on screen, pass `api.onSettings(cb)` the
function that re-applies it: `api.onSettings(draw)` runs `draw` on every change
and once as soon as the settings are loaded, after floaty has updated its cache.
Do not register your own `listen("floaty-settings-changed")` for this — that puts
your handler in a race with floaty's cache updater, and yours can run with the
values from before the change. `api.settings()` reads the current values at any
time.

### The `api` object

Everything a plugin needs from floaty. Use this instead of importing floaty's
own modules: this surface stays stable, floaty's internals do not.

| Member                                | What it does                                                                                                                                                                                                                                                                                                                                     |
| ------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `api.invoke(cmd, args)`               | Call an allowlisted backend command (`ALLOWED_PLUGIN_COMMANDS` in `src/widgets/plugin.ts`: record/list/refresh, settings read, monitor/screen queries, hit rects, log, and heartbeat). `floaty_refresh` takes `{ ids }` and remounts those widgets: the way to make floaties you moved or changed from your own widget notice their new records. |
| `api.log(msg)`                        | Append to `%APPDATA%\com.floaty.app\floaty.log`. The only way to see inside the overlay — use it while developing.                                                                                                                                                                                                                               |
| `api.record.load(id)`                 | The widget's record: `id`, `kind`, `x`, `y`, `data`.                                                                                                                                                                                                                                                                                             |
| `api.record.save(rec)`                | Persist it. `data` is yours.                                                                                                                                                                                                                                                                                                                     |
| `api.enableDrag(el, rec, opts?)`      | Make `el` drag the widget around (whole surface, or a title bar) **and keep the position saved**. A press only becomes a drag after ~4px of travel, so clicks still reach your own handlers, and buttons/inputs/the resize grip keep working.                                                                                                    |
| `api.setPos(id, x, y, {transient})`   | Move the widget (keeps the desktop's hit rects in step). The widget's own position is written to its record, so a later `record.save` is not needed to make it stick; another floatie's id is the low-level move instead, and that one _does_ need the save. `transient: true` says the move is scaffolding — see below.                         |
| `api.setSize(id, w, h, {transient})`  | Resize the widget's slot. The widget's own size is written to its record; another floatie's is the low-level resize. `transient: true` for a stretch to catch the mouse — see below.                                                                                                                                                             |
| `api.addPinMenu(wrap, getRec, opts?)` | The standard right-click menu for this widget. `opts.rows(api)` adds the plugin's own rows above the standard ones — `row`, `run`, `divider`, `note`, `close`, and `swap` to draw a list in place of the commands (how the live2d model picker works).                                                                                           |
| `api.addResizeHandle(wrap, rec)`      | Bottom-right grip that resizes and saves the record. Its floor is the manifest's `minSize` (or the built-in kind's limit); nothing to pass.                                                                                                                                                                                                      |
| `api.removeSelf(rec)`                 | Remove the widget, asking first when the user enabled confirmation.                                                                                                                                                                                                                                                                              |
| `api.settings()`                      | Current global settings (`gravity`, `bounce`, …).                                                                                                                                                                                                                                                                                                |
| `api.onSettings(cb)`                  | Run `cb` on every settings change, and once when the settings are first loaded. This is how a widget follows a setting — see [the note above](#indexjs).                                                                                                                                                                                         |
| `api.watchSettings()`                 | Make sure the settings have been loaded once. `settings()` reads whatever is cached, and this reports nothing back to you.                                                                                                                                                                                                                       |
| `api.displayName(name)`               | The desktop's caption rule: `Arc.lnk` → `Arc`, while a file keeps its extension. Use it for any label that names a file.                                                                                                                                                                                                                         |
| `api.monitorArea()`                   | The desktop area the widget may use: `{ x, y, w, h }`. Every screen, not just the primary — one overlay covers the whole arrangement, so a widget can sit or be dragged on any monitor.                                                                                                                                                          |

#### `apiVersion` 2

A manifest that says `"apiVersion": 2` gets four more members. Nothing was removed and
nothing changed shape, so a plugin written against 1 keeps working exactly as it did —
it simply does not see these.

| Member                     | What it does                                                                                                                       |
| -------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| `api.notify(title, body?)` | Say something in a Windows notification. Raised by floaty, not by your plugin directly, so it costs you no permission of your own. |
| `api.every(id, ms, fn)`    | Run `fn` every `ms`. The timer belongs to the widget: floaty clears it when the widget is removed or remounted.                    |
| `api.after(id, ms, fn)`    | The same, once, `ms` from now.                                                                                                     |
| `api.on(id, event, fn)`    | Follow one of floaty's own events (below). Returns a function that stops listening. Cleaned up with the widget.                    |
| `api.apiVersion`           | `5` on this build (or the manifest's declared `apiVersion`, 1–5).                                                                  |

`id` is the widget record id you were mounted with — the same one
`api.record.load` takes. Every timer and listener is keyed by it.
`examples/plugins/countdown` shows `api.every` in use.

The events are floaty's own, not a private channel between plugins: `"settings"`
(the settings changed), `"widget-updated"` (a record was rewritten — a rename on
disk, a resize), `"widget-removed"`, `"plugins-changed"` (a plugin was installed,
removed, enabled or disabled), and `"display"`, whose payload is
`{ display: "on" | "off" }` — the screen went away or came back. That last one is
the one worth having: a widget that animates, polls or draws has a reason to stop
while nobody is looking at it.

A plugin that says `"apiVersion": 1` and calls one of these gets a sentence saying
so (`api.every needs "apiVersion": 2 in plugin.json`), rather than a type error.

#### `apiVersion` 3

A manifest that says `"apiVersion": 3` gets one more member, and may declare `sources`.
Nothing it had before changed shape.

| Member             | What it does                                                                                                                                                                                      |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `api.source(name)` | The text of the source the manifest declares as `name`. Floaty fetches it, at most once per that source's `every`, and answers every call inside that time with the same text, or the same error. |

A source is the one way a plugin reaches the internet, so it is held to the same terms
everywhere:

- The address is fixed in `plugin.json` and shown in the approval dialog. The plugin names a
  source; the page never supplies an address, and nothing in the plugin's code can change one.
- Only `https`, on port 443, to a domain name. If any address the name resolves to is this
  machine, your network, a link-local address or a cloud metadata address, the request is refused.
- No redirects. Ten seconds for the whole request, and 512 KiB for the answer, which must come
  back with a success status. The request identifies itself as `Floaty/<version>`.
- Each attempt is logged in `floaty.log` as `[net] <plugin> <source> GET <host><path>`. The query
  string is not logged.
- The answer is text. Put it in with `textContent`, never as markup: a source is someone else's words.

What a plugin can send to the internet is therefore the fixed address and the moment it asked.
The approval lists every address so you can judge that.

#### `apiVersion` 4

A manifest that says `"apiVersion": 4` gets one more member. Nothing it had before changed
shape.

| Member               | What it does                                                                                                                                                                                                                                                |
| -------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `api.style(id, css)` | Install a block of CSS for the widget `id`. It is applied as a constructed stylesheet, so it works in the installed build where the CSP refuses `<style>` elements a script creates. It is removed with the widget; the returned function removes it early. |

A `<style>` element was the old way to style a widget, and it still works in `tauri dev`.
In the installed build it does not: `style-src 'self'` refuses it, so the widget draws
unstyled. `api.style` is the same CSS through CSSOM, which `style-src` does not govern:

```js
async mount(root, id, api) {
  const remove = api.style(id, `.cd-wrap { background: var(--panel-bg); }`);
  // ...build the widget...
  return remove; // optional: the widget's own cleanup removes it too
}
```

Floaty also adopts `<style>` elements an older plugin appends to its own widget, so an
installed plugin written before this version keeps looking right. New plugins should use
`api.style`, which also updates cleanly when a widget is remounted.

#### `apiVersion` 5

A manifest that says `"apiVersion": 5` may declare `localServices` and receives
`api.localService(name)` to talk to companion daemons on this machine without relaxing
Floaty's webview CSP. Nothing from versions 1–4 changed shape.

| Member                             | What it does                                                                                                                                                                                                               |
| ---------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `api.localService(name)`           | Returns a client bound to a service declared in `plugin.json` under `localServices`. Throws if `name` was not declared or if `apiVersion < 5`.                                                                             |
| `svc.request(path, opts?)`         | Sends a loopback HTTP request (`GET`, `POST`, `PUT`, `PATCH`, `DELETE`) to `http://127.0.0.1:<port><path>`. Objects passed as `body` are JSON-serialized automatically. Returns `{ status, ok, headers, body, json() }`.   |
| `svc.stream(widgetId, path, opts)` | Opens an SSE stream (`GET` or `POST`) and delivers parsed frames to `opts.onEvent({ event, data, id? })`, errors to `opts.onError`, and EOF to `opts.onClose`. Returns a close function and also closes on widget unmount. |
| `svc.openInBrowser(path?)`         | Opens `http://127.0.0.1:<port><path>` (default `/`) in the user's default browser via the shell's `open` verb.                                                                                                             |

Every local service call is enforced by Rust on the same trust model as `sources`:

- Only `http://127.0.0.1:<port>` for ports (`1024–65535`) declared in the approved manifest; the
  approval and install dialogs list every declared local service explicitly.
- No redirects and no system proxy (`no_proxy`), so a local service cannot bounce Floaty to
  the LAN or internet.
- Strict path validation (must start with `/`, max 2048 chars, no control characters, no `//`,
  `\`, or `@` before `?`) and a safe header allowlist (`authorization`, `content-type`, `accept`,
  `last-event-id`, `x-*`; `host` overrides are refused).
- Request and response bodies are capped at 2 MiB (60 s timeout for `request`; no total timeout
  for SSE streams, with 10 s connect timeout). Active SSE streams are cancelled automatically
  when a widget unmounts or when the plugin is disabled, replaced, unapproved or removed.

```json
{
  "apiVersion": 5,
  "localServices": [{ "name": "automous", "port": 7432 }]
}
```

```js
async mount(root, id, api) {
  const svc = api.localService("automous");
  const res = await svc.request("/api/health");
  const stop = await svc.stream(id, "/api/events", {
    onEvent: (ev) => api.log(`${ev.event}: ${ev.data}`),
  });
  return stop; // optional: widget cleanup closes the Rust stream too
}
```

#### The plugin API version

`apiVersion` is a compatibility number, separate from floaty's own version: the app can
be 0.3.3 while the plugin API is 5. It is `PLUGIN_API_VERSION` in
`src-tauri/src/plugins.rs`, mirrored by `WIDGET_API_VERSION` in `src/widgets/plugin.ts`
and kept in step by `scripts/check-plugins.mjs`.

It changes only when the surface a plugin sees changes. A break needs three things, not
one: the bump, a line in [CHANGELOG.md](../CHANGELOG.md), and a deprecation window of one
release, during which a manifest carrying the old number still loads and is warned about
rather than refused. Version 5 is the bump for `api.localService` and `localServices`;
version 4 is the bump for `api.style`; version 3 was the bump for the `api.settings()`
change in the changelog. Manifests that say 1, 2, 3 or 4 still load with the surface they
were written against, and the log flags each plugin written against an older number, so an
old one is easy to find.

Style the widget yourself: size the container to `100%` and install its CSS with
`api.style(id, css)`. A `<style>` element looks right in `tauri dev` but the installed
build's CSP refuses it (the widget draws unstyled there); `api.style` goes through CSSOM
and works in both. To look like the built-in panels, build your card from
the values the panels use — `linear-gradient(160deg, rgba(20,18,38,.84),
rgba(28,24,52,.74))`, `1px solid rgba(255,255,255,.13)`, `16px` radius,
`var(--card-shadow)` for the elevation, `#ece9ff` text with `tabular-nums`, small
caps captions at 55% opacity — or use the `--panel-bg` / `--panel-border` /
`--panel-radius` / `--panel-ink*` variables on `:root` (a built-in does; an
installed plugin should inline the values, since floaty's stylesheet is not part
of the plugin contract).

### Debugging

- `api.log("…")` → `%APPDATA%\com.floaty.app\floaty.log`.
- A plugin that fails to import is logged (`[plugin] <id> failed to load: …`) and
  skipped; a `mount()` that throws is logged too (`[overlay] mount <id> failed: …`).
- Edit the files, press **rescan**, and both windows reload — no restart.
  A `plugin.json` you broke is reported by name in settings.
- A settings edit logs what each window received and what each widget did with it
  (`[motion] desktop-overlay settings: ratio=0 …`, `[motion] app-17 -> static …`),
  so "it only took effect after a restart" can be read out of the log instead of
  guessed at.

### Desktop items

A widget whose manifest carries `desktopItem` is not free-floating: its record
mirrors an entry in the root folder floaty is pointed at. `pathKey` names the field
that holds the path (the frontend's `desktopItemFor(kind)` tells you whether a kind
is one of these), `noun` is what the removal dialog calls it, and `group: true`
means other items can be dropped into it.

`pathKey` defaults to `"target"`, the one-item convention an app or a file follows.
A `group: true` item has to name its own: a group is not one item, so `read_plugin`
refuses a manifest that leaves it out rather than pointing the kind at a key its
records never write.

The root is watched, so an item added, renamed or deleted on disk appears, moves or
leaves on the desktop while floaty runs — a rename keeps the floatie's id,
position and icon. Removal is only ever applied to entries that are direct children
of the root, and only when the whole directory could be read. If you write a kind
of this sort, expect `rec.data` to be reconciled with the disk rather than owned by
your widget.

### Reference plugins

The examples install as they stand — copy the folder into your plugins folder and
press rescan — and [`examples/plugins/README.md`](../examples/plugins/README.md)
covers that, along with what each one is worth reading for. What follows is the
design behind them.

[`examples/plugins/countdown`](../examples/plugins/countdown) is a complete,
commented plugin: it saves state in the record, redraws every second, and wires up
dragging, the right-click menu and the resize grip — with no dependencies. Copy it into your
plugins folder as a starting point.

[`examples/plugins/zen`](../examples/plugins/zen) is the one that reads from the internet: it shows a line from GitHub's Zen, fetched by floaty from the address its `plugin.json` declares. Read it for `sources` and `api.source`.

[`examples/plugins/trail`](../examples/plugins/trail) is the other half of the
picture, for a plugin that acts on the desktop instead of sitting on it: it resizes
its own slot to the monitor area to take the mouse (the overlay is click-through
outside a widget's own rectangle), captures strokes on a canvas, then moves the
_other_ floaties with `floaty_list`, `api.setPos` and `api.record.save` — and calls
`floaty_refresh` so the ones already on screen re-read their records instead of
carrying on falling. Its two modes are the interesting part: **single** treats each
stroke as an instruction and arranges at once, staying open so the next stroke moves
them again; **multiple** accumulates paths and arranges only when the user presses
done. Enter leaves either mode (in multiple it arranges first), and escape does the
same without a word about cancelling. A mode's surface is its own thing, not the widget
stretched over the desktop: the panel hands its slot the monitor area so the mouse
reaches the drawing, hides itself (header, hint, count, buttons) for as long as the mode
is open, and comes back exactly as it was. Four things it shows that are worth copying:
hang the canvas off `document.body`, or a slot can clip it; clear the canvas before
filling it, or a see-through fill composites over the opaque one from the last paint
and stays opaque; keep a mode's own state (`session`) apart from the saved state until
the user confirms it, so escape really is a cancel; and space a run of icons by **one gap
for every pair** — an even split of the path — rather than giving each pair exactly the
room its local direction demands. The latter is defensible pair by pair and looks wrong:
a path that steepens then flattens comes out bunched where it steepened and sparse where
it flattened. The two ends are inset by half an icon plus the edge margin when the path
ends near a screen edge, so the first and last icons are not clamped inwards while their
neighbours stay put; an interior end needs no inset, so it keeps the path's full length
for spacing. An icon that lands on one from another trail, or a curving path that doubles
back on itself, is nudged along its own path to a clear place — but only when one exists:
a trail that is genuinely full keeps its even run and says so in the log. The
icons are then shared between the trails **by length, not by count** — a short trail
given as many icons as a long one is cramped while the long one is sparse, and the
spacing either side of a crossing stops matching; what is wanted is the same gap on every
trail, and that gap is (total length)/(icons), so each trail's share of the icons is its
share of the length. Largest-remainder rounding, a floor of one icon per trail while
there are icons to spare, and membership decided by which trail an icon is nearest to
(so nothing crosses the desktop to reach its place). Each icon it places is marked
`arranged` and `pinned` on its own record, which is what makes an arrangement survive a
restart: the overlay's layout pass leaves any record that has a position exactly where it
is — off the edge of the screen and overlapping a neighbour included, because the user put
it there — and only gives a place of its own to a record the backend has never placed
(one written at 0,0), which is how a freshly scanned icon still lands somewhere clean.

**Save and load** work like a visual novel's save screen, because that is the shape people
already know: `save` asks for a name, `load` opens a page of slots — nine to a grid page —
with a page box you can type into and arrows either side (a page number of 0 or less is not
a page, and anything past the end lands on the last page), and `quick save` / `quick load`
keep one unnamed slot at each end of the same idea. Slots are never capped; pages go on for
as long as there is something to put on them. Each card carries its own `✎` and `×` — rename
in place on the card (Enter keeps it, escape drops it, clicking away keeps it), or forget the
slot entirely — and the page's escape-to-close handler deliberately ignores the key while a
field inside the page has focus, since it listens on the window in the capture phase and
would otherwise close the page out from under a rename.

A slot holds **the paths and nothing else** (`{name, at, paths, thumb}`), and a load works the
icons out again by running the arrangement on those paths — the same code path the drawing
modes use, entered "silently" (`openMode(mode, {silent: true, paths})`, which skips the
surface, the slot resize and the panel hiding, and arranges straight away). That is what
makes a slot meaningful later: one saved with twenty icons still means something when the
desktop has eighteen, and one saved before an icon existed still picks that icon up.

`thumb` is a small PNG of the paths, scaled to the monitor's shape and drawn onto a card
above its name, so a slot is recognised rather than guessed at. A slot saved before
thumbnails existed shows a hatched blank in its place.

Nothing that stretches the widget's slot over the monitor to catch the mouse — a drawing
mode, and the page too — may do it with a plain `api.setPos` or `api.setSize`: a stretch is
scaffolding, not the widget's place or its size, and the plain calls store both in the
widget's record. A plain `setPos` would store `(0,0)`, the top-left corner of the slot it
was measuring, over the place the user put the panel; a plain `setSize` would store the
monitor's width and height as the widget's own, and the next restore — or the next
`record.save` — would make a full-desktop panel permanent. Pass `{transient: true}` for the
stretch on both calls: it moves and resizes the slot and leaves the record alone. The plain
`setPos` and `setSize` that put the panel back are what store the place and size again.

Anything that stretches the widget's slot over the monitor to catch the mouse — a drawing
mode, and the page too — must **re-read the widget's own record first**, or closing it puts
the panel back where it was when the plugin mounted instead of where the user left it. The
page re-reads before it reserves the slot; a page that moves the widget is a page that
should not have. It must also **snapshot the panel's own place and size at that moment**
and restore _that_: the record is the record you are restoring from, so reading the
destination back out of it is restoring the stretch you just undid.

The surface shows the previous drawing while it is idle, in **both** modes, and drops it
the moment a new stroke starts — what is on the surface is what is being decided now. In
single mode the session _is_ the previous path, so it clears on `pointerdown`; in multiple
the session is the work in progress and the earlier strokes stay part of it.

## Built-in plugins

Same contract, but shipped inside floaty. Adding one is three edits:

1. **`src-tauri/src/plugins.rs`** — add a `PluginDef`:

   ```rust
   PluginDef {
       id: "counter",
       name: "Click counter",
       description: "A desktop click counter.",
       default_size: (160.0, 160.0),
       resizable: false,
       default_data: || serde_json::json!({ "count": 0 }),
       custom_size: None,
       desktop_item: None,
       add_label: Some("+ counter"),
       layout_priority: 10,
   },
   ```

   `custom_size` is the per-record clamp used by resizable widgets
   (`fn(base, data) -> (w, h)`, usually `size_from_wh(base, data, min, max)`).
   Add the id to the `KINDS` list in the tests.

2. **`src/widgets/counter.ts`** — the module, exporting a `FloatyPlugin`:

   ```ts
   import { loadRecord, saveRecord, addPinMenu, watchPluginEnabled } from "./lib";
   import { floatie } from "./floatie";
   import type { FloatyPlugin } from "./plugin";

   export const counterPlugin: FloatyPlugin = {
     kind: "counter",
     async mount(root, id) {
       watchPluginEnabled("counter");
       const rec = await loadRecord(id);
       // ... build the DOM, then addPinMenu(root, () => rec)
       if (rec) floatie(rec).resizeHandle(root);
     },
     describe: (rec) => `count: ${String(rec.data["count"] ?? 0)}`,
   };
   ```

   No `name`, size or label here — the manifest owns those.

3. **`src/widgets/plugin.ts`** — import it and add it to `BUILTINS`. The registry,
   `pluginFor`, `allPlugins` and `layoutPriority` derive from that one list.

Then `npm run build` (which runs `node scripts/check-plugins.mjs`) and add the CSS
block plus a `.k-<kind>` chip colour in `src/style.css`. The check script fails
when the two id lists disagree or when a JSON field the frontend reads was
renamed — that is the guard rail the old two-registry setup was missing.

**Never keep a kind list anywhere else.** Core code asks the manifest instead:
`pathOf(rec)`, `desktopItemFor(kind)`, `pluginSize(rec)`, `layoutPriorityFor(kind)`,
`isDesktopItem`. Testing `kind === "folder"` in shared code is how a new kind
silently loses the shell verbs.

### Lazy-load heavy runtimes

Do not statically import pixi, a 3D engine or an audio stack in a plugin
descriptor or in settings. Follow `src/widgets/live2dPlugin.ts`: keep the
descriptor light and `await import("./heavy")` inside `mount()`, so the overlay
and settings window stay cheap for every other widget.

### Standard helpers in `src/widgets/lib.ts`

Built-in plugins may import these directly (third-party plugins get the equivalent
through `api`):

- **Records and settings** — `loadRecord`, `saveRecord`, `currentSettings`,
  `onSettings`, `refreshSettings`, `watchSettings`, `watchPluginEnabled`. Follow a
  setting with `onSettings(cb)`, never with your own settings listener.
- **Position and size** — `floatie(rec)` in `src/widgets/floatie.ts` owns a floatie's place,
  its size and the gesture that moves it: `place(x, y, { transient })`,
  `size(w, h, scale?, { transient })`, `position()`, `commit()` and `watch()`. The record is
  the position and a slot is a view of it, so nothing reads a position back out of a slot.
  `setWidgetPos`, `setWidgetSize` and `logicalPos` in `lib.ts` are the low-level primitives
  that session uses — call them only for a floatie this page holds no record for.
  `monitorArea`, `overlaySlots`, `isOverlayMode`, `isTopLayer` and `enforceDesktopLayer` are
  still here.
- **Interaction** — `floatie(rec).attachDrag(el, opts)` and
  `floatie(rec).resizeHandle(el)` in `floatie.ts`; `addPinMenu`, `removeSelf`,
  `confirmRemoveDialog`, `describeForConfirm`, `makeBar`, and `notifyDragging` +
  `notifyDragMove`, which arm the desktop's drop and merge preview while an icon is dragged
  by hand.
- **Presentation** — `applyFloatieAnimation` (the shared motion modes),
  `iconIsMissing` (whether an icon URL still needs resolving) and `displayName`
  (the caption rule, so a label that names a file matches its neighbours).

Kind facts come from the manifest instead: `pathOf`, `desktopItemFor`,
`pluginSize`, `isDesktopItem` and `layoutPriorityFor` in
`src/widgets/pluginManifest.ts`.
