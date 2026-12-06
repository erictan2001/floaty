# Floaty - the words

The vocabulary the code and the docs are supposed to agree on. Terms only: no design, no
implementation. When a word here and a word in the code disagree, one of them is wrong and
it is worth saying so out loud.

**floatie** - anything Floaty puts on the desktop: an icon, a file, a folder, a widget. The
unit a drag moves and the undo stack records. (Code: `floaty_dropped_inner`, `rehome_stranded`.)

**widget** - a floatie that is not a file: a note, a clock, a Live2D model, a visualizer, a
system monitor. Widgets are made by Floaty; files are found in the watched folder.
(Code: `WidgetRecord`.)

**kind** - the type of a widget, the string in a record's `kind` field. Exactly the `id` of
the plugin that provides it: `note`, `clock`, `live2d`, `visualizer`, `sysmon`. (Code:
`PluginDef.id`, `BUILTINS`.)

**plugin** - a _source_ of kinds. A built-in plugin ships inside Floaty; a third-party
plugin is a folder under the app-data `plugins/` directory with a `plugin.json`. A plugin
is never a thing on the desktop - the widget it creates is. One validator reads a
`plugin.json` — `plugins::read_plugin` — and the examples under `examples/plugins` are
held to it by a test, so there is one rule set rather than one per language.

**panel** - retired. It meant "a widget with a body you can drag by", which is most of them,
so it distinguished nothing. Still in the code; not in the docs, not in new code.

**root** - the one folder Floaty watches and treats as the desktop.

**record** - everything Floaty remembers about one floatie: its `id`, its `kind`, where it sits,
and the data its kind needs. The thing a drag moves, the undo stack copies, and the store keeps.
(Code: `WidgetRecord`.)

**store** - the desktop, remembered: every record, in memory, written out to disk as one file.
Reading it is not changing it, and a record that was removed stays removed even if a window
saves it again on its way out. (Code: `store::with`, `store::StoreData`.)

**approval** - the user's agreement to run a plugin's code, recorded as the fingerprint of that
plugin's folder at the moment they agreed. Edit the files and the approval lapses until it is
given again. Built-ins are Floaty's own code and need none. (Code: `plugin_trust`,
`plugin_approved`.)

**native approval** - a yes or no that a plugin's install, approval or removal needs from the person, asked in a dialog the backend raises. The page starts the action and cannot answer the dialog. (Code: `native_confirm`.)

**plugin source** - an outside address a plugin declares under `sources` in its manifest and reads with `api.source(name)`. Floaty fetches it, at most once per the source's `every`; the page never supplies the address. Not the _source_ of a plugin's kinds, which is the word above. (Code: `plugin_source`.)

**overlay** - the transparent, full-screen, always-at-the-bottom window per monitor that
draws every floatie. One per screen; not the desktop itself.

**arrangement** - the desktop as one value: the rectangle its floaties' places are chosen in,
`0,0 1440x960`. A display reports one whenever it changes, and reports shapes it does not stay
in, so an arrangement is acted on only once it has stood still. (Code: `screens::arrangement`,
`ARRANGEMENT_SETTLE_MS`.)

**displaced** - a place that had to be given up because the arrangement changed, kept on the
record so the arrangement it was chosen for can have it back. Honoured only while the floatie
still stands where that move left it. (Code: `screens::Displaced`, `Displaced::returns`.)

**session** - one floatie's place, its size, and the press that is moving it: the one owner,
made on demand for a record and reached with `floatie(rec)`. The record is the position and
a slot is a view of it, so a page that draws a floatie and the backend that stores it are
never two opinions — the session writes both. (Code: `src/widgets/floatie.ts`.)

**placement** - where a floatie goes: the grid, the margins, the floor icons stack up from,
and how much overlap still counts as clear. A policy, not a state: the load pass gives a
place to records that have none and leaves every saved position alone, and "tidy the
desktop" is the same policy asked for a deliberate rearrangement. (Code:
`src/widgets/placement.ts`.)

**presence** - whether Floaty should be showing and animating right now: hidden when a
fullscreen app is in front, quiet when the machine has been idle. Decided per screen,
applied to the machine as a whole.

**scene** - a named snapshot of how the floaties that existed at save time are arranged:
place, size when one was saved, overlay layer, and the pinned/arranged flags. Applying it
moves what is still there; it never brings back a deleted floatie or overwrites a note,
file, folder or plugin's content. (Code: `scenes::plan_scene_apply`, `floaty_scene_apply`.)

**focus session** - the one pomodoro state every clock shows and the launcher can start:
phase, running or paused, remaining time, focus and break lengths, and completed rounds.
Not a floatie _session_ (above): there is one per app, it lives in memory, and restarting
Floaty ends it. (Code: `focus`.)

**palette command** - a launcher row for a query that begins with `>`. The backend builds
a typed action, and only the backend can run it; the page cannot name an IPC command.
(Code: `palette_actions`.)
