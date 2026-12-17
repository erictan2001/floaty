# Floaty

[![CI](https://github.com/erictan2001/floaty/actions/workflows/ci.yml/badge.svg)](https://github.com/erictan2001/floaty/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/erictan2001/floaty)](https://github.com/erictan2001/floaty/releases/latest)
[![License](https://img.shields.io/github/license/erictan2001/floaty)](LICENSE)

Your Windows desktop, but the icons float.

Floaty takes a folder — normally your real Desktop folder — and turns what is in it
into objects that fall, bounce and pile up on the wallpaper. Shortcuts launch apps,
documents are file icons, subfolders are folders, and dragging one file onto another
really moves it on disk. Sticky notes, a pomodoro clock, a Live2D
companion, an audio visualizer and a system monitor float in the same space.

## Start here

Floaty turns a folder (normally your Desktop) into icons that fall, bounce and pile up
on your wallpaper. It is **Windows 10 and 11 only**.

1. Download the NSIS installer (`Floaty_<version>_<arch>-setup.exe`) from the
   [latest release](https://github.com/erictan2001/floaty/releases/latest).
2. Run it. SmartScreen may warn that the app is unsigned: choose _More info_ →
   _Run anyway_.
3. On first run, pick the folder Floaty should use as your desktop. Your real Desktop
   is the usual answer; you can change it later in **Settings → Add**.

![Floaty on a desktop](screenshots/desktop-screenshot.png)

## What it is, in plain words

**Your folder is the desktop.** Point Floaty at a folder and everything inside it
becomes a floatie. It watches the folder, so a file you add, rename or delete in
Explorer shows up, moves or vanishes on the desktop straight away (and **Settings → Add**
also has a manual **sync** trigger when needed).

**The files are real.** When you drop one floatie onto another they become a folder,
and the files genuinely move into it on disk. Removing a file floatie sends it to the
Recycle Bin. Nothing is a mock-up, and nothing is copied anywhere.

**Gravity is the interaction.** Icons fall and settle on the floor of the screen.
Drag one and it lands where you let go. Drop it squarely on a second icon and the two
arm a merge preview first, the way Android shows the folder you are about to make.

**Widgets live there too.** The same physics, the same settings, one right-click from
pin-on-top — see [Architecture & widgets](docs/ARCHITECTURE.md#built-in-widgets).

**One overlay per screen.** Floaties can live on a second monitor and be dragged
between monitors mid-drag, each screen rendering at its own scale factor. See
[Floaty Architecture](docs/ARCHITECTURE.md).

**A launcher and a log.** `Ctrl+Alt+Space` opens a search palette on the screen your
pointer is on, and **Settings → Diagnostics** shows the log tail, the monitor
inventory and where every window actually is — when something looks wrong, that pane
is the bug report.

**Scenes, and one focus timer.** Save the layout you are working in as a scene and bring
it back from **Settings → Scenes** or by typing `> scene <name>` in the launcher, which
also runs `> tidy`, `> undo`, `> note <text>` and the rest. A clock's pomodoro is one
session shared by every clock: start it on one, pause or reset it on another, or type
`> focus 40`.

![The launcher palette open over the desktop](screenshots/palette.png)

## Try it

```bash
npm install
npm run tauri dev
```

The first run asks which folder to use as your desktop — your real Desktop is the
usual answer, and you can change it later in **Settings → Add**. Everything
Floaty stores lives in `%APPDATA%\com.floaty.app\`; the log is
`%APPDATA%\com.floaty.app\floaty.log`, and it rotates rather than being wiped.

To build an installer instead, see [Working on Floaty](docs/DEVELOPING.md).

## What is under the hood

A Rust + Tauri v2 backend that owns the windows, the file watching and the disk
operations, and a plain-DOM TypeScript frontend (Vite) that draws the widgets. No UI
framework: each widget builds its own DOM and throws the tree away when it
re-renders. Everything on screen is one full-screen transparent overlay window per
monitor, so the GPU cost tracks the overlay, not the number of widgets.

| I want to...                             | Read                                        |
| ---------------------------------------- | ------------------------------------------- |
| understand architecture, widgets & files | [Floaty Architecture](docs/ARCHITECTURE.md) |
| check Win32, store & security invariants | [System Invariants](docs/INVARIANTS.md)     |
| build it, run it, check it               | [Working on Floaty](docs/DEVELOPING.md)     |
| write or install a plugin                | [Plugins](docs/PLUGINS.md)                  |
| contribute to Floaty                     | [Contributing Guidelines](CONTRIBUTING.md)  |
| report a security vulnerability          | [Security Policy](SECURITY.md)              |
| see what changed in each release         | [Changelog](CHANGELOG.md)                   |
| publish a version                        | [Shipping a release](docs/RELEASING.md)     |

![The General settings pane](screenshots/settings-general.png)

## Known limits and honesty

Floaty is Windows-only and built with heavy AI assistance; both are stated plainly in
[Working on Floaty](docs/DEVELOPING.md#built-with-ai), along with the list of things
it does not do yet.

Floaty makes outside requests only for the update check (when you press its button) and for the HTTPS `sources` a plugin declares and you approve (plus loopback-only `localServices` under Plugin API 5). There is no telemetry. [The details are in Architecture](docs/ARCHITECTURE.md#outside-requests).

## License

See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) (for bundled Live2D runtimes and third-party dependencies).
