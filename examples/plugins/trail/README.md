# Trail

Draw a path across the desktop and the app, file and folder icons line up along
it — evenly spaced, in order, and pinned where they land so the arrangement is
still there tomorrow.

![Trail on a desktop](../../../screenshots/trails/desktop-screenshot.png)

This is the example to read if you want a plugin that _acts on the
desktop_ rather than sitting on it; for a plain widget, read
[countdown](../countdown) first.

## Using it

Add it from **+ New floatie** → _+ trail_, or drop the folder into your plugins
folder (see the [examples README](../README.md)). It appears as a small panel
that you drag by its top bar, like any other floatie.

| Control                         | What it does                                                                                                                                                                                                                                                               |
| ------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **single**                      | Every stroke is the instruction: the icons walk onto the path you just drew, and the surface stays open so the next stroke moves them again.                                                                                                                               |
| **multiple**                    | Draw as many paths as you like; nothing moves until you press **done**.                                                                                                                                                                                                    |
| **done** / **esc**              | Leave the surface and turn the panel back into a panel. In **multiple** nothing has moved until **done** (or Enter) arranges along every path; escape leaves without arranging anything. In **single** each stroke already arranged, so escape simply stops where you are. |
| **save**                        | Name the arrangement (`trail 1` by default — type over it, Enter keeps it, Escape drops it). The paths are stored in the widget's own record.                                                                                                                              |
| **load**                        | A page of nine slots: a picture of each arrangement above its name, a page box you can type into with arrows either side, and per-slot **✎** to rename it in place and **×** to forget it.                                                                                 |
| **quick save** / **quick load** | One unnamed slot, at each end of the same idea.                                                                                                                                                                                                                            |
| **×** (top right)               | Remove the trail floatie. Right-click the panel for the standard menu — pin on top, remove.                                                                                                                                                                                |

A stroke shorter than about 140px is read as a slip of the hand rather than a
path, and says so. A **load** works the icons out again by re-running the
arrangement on the saved paths, so a slot saved with twenty icons still means
something on a desktop with eighteen — and it picks up icons that did not exist
when you saved it.

The panel asks for a taller slot (182px) the first time it mounts, because the
quick save / quick load row needs the room; existing slots grow once and stay
grown.

## What to read in `index.js`

The file is long because the problem is. The parts worth stealing:

- **A mode is how a plugin gets the mouse.** Floaty makes the desktop
  click-through outside a widget's own rectangle, so "draw on the desktop" means
  the panel first _becomes_ the monitor area: its slot is stretched with
  `api.setPos(..., {transient: true})` **and `api.setSize(..., {transient: true})`**,
  the canvas is hung off `document.body` so nothing clips it, and the panel hides
  itself until the mode closes. The `transient` flag matters on _both_ calls — a
  plain move or resize is the widget's own place and size, and both are written to
  its record. Get it wrong on the resize and the record says the panel is the size
  of the screen, and the restore below then hands the panel the whole desktop.
- **A restore comes from a snapshot, not from the record.** Both `openPage` and
  `openMode` re-read the record (the user may have dragged the panel since mount),
  then keep the panel's own place and size in a local `pageAt`/`panelAt` and put
  _that_ back on the way out. Reading the destination back out of the record you
  are restoring from restores the stretch you just undid — and any plugin action
  that saves in between (renaming a slot, forgetting one) then makes it permanent.
- **Moving another floatie** is two calls and a refresh: `floaty_list` to read the
  desktop, `api.setPos` + `api.record.save` for each item, then `floaty_refresh`
  so the widgets already on screen re-read their records instead of carrying on
  falling. Coordinates are integers; the backend refuses a record carrying a
  float.
- **One gap for the whole run.** Icons are spaced evenly along the path (not by
  the room each pair's local direction wants), and the icons are shared between
  several trails by _length_ — a trail's share of the icons is its share of the
  total length. The first and last places are inset by half an icon when the path
  ends near an edge, so they are not clamped inwards; a pair that still overlaps
  is moved along its path when a clear place exists.
- **`openMode(mode, {silent: true, paths})`** is the same code path a load uses:
  it skips the surface, the slot resize and the panel hiding, and arranges
  straight away.

[`docs/PLUGINS.md`](../../../docs/PLUGINS.md#reference-plugins) has the reasoning
behind each of those, including the four ways the arrangement was wrong first and
the two ways this panel could fail to give the desktop back.

`npm run verify:trail-page` drives this module in a real overlay and checks both
gestures give the panel back — the drawn size, its place, and that no save along
the way recorded the screen's size as the panel's.
