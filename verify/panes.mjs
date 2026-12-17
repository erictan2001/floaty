/**
 * Render every settings pane for real, with the Tauri IPC stubbed, and report
 * what each one drew.
 *
 * Run with the Vite dev server up (any port; pass it as the first argument):
 *
 *     npm run dev                       # in one terminal, :1420
 *     npm run verify:panes              # in another
 *
 * Why this exists: the settings window is a plain webview page, so the whole UI
 * can be exercised without the app — and without a second floaty fighting over
 * `floaty-store.json`. What it catches that `tsc` cannot: a pane that throws while
 * drawing (an unhandled promise, a field the stub did not answer), a row that
 * overflows the settings window, a button that disappears when its card re-renders,
 * or a refresh that rebuilds the pane under a control the user is holding.
 *
 * The stub answers the same commands the backend does, with plausible values, and
 * records every call — so an action's invoke *sequence* can be asserted too
 * (`floaty_set_settings` then `floaty_sync_files`, and in that order). It is the
 * reference stub: panes.mjs is what another probe's stub is measured against.
 */

import path from "node:path";
import { fileURLToPath } from "node:url";
import { launchChrome } from "./cdp.mjs";
import { App, probe } from "./runtime.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const base = (process.argv[2] ?? "http://localhost:1420").replace(/\/$/, "");
const shiny = process.argv.includes("--shot");
const only = process.argv.slice(3).filter((a) => !a.startsWith("--"));

/** The panes a run covers; `npm run verify:panes -- http://localhost:1420 desktop`. */
export const PANES = [
  "general",
  "scenes",
  "desktop",
  "add",
  "motion",
  "plugins",
  "diagnostics",
].filter((pane) => only.length === 0 || only.includes(pane));

/**
 * The stub. Keep it honest about *shape*: a field a real command returns but this
 * omits is a pane that looks fine here and breaks in the app, which is the one
 * way a probe like this is worse than nothing.
 */
export const STUB = `(() => {
  const callbacks = new Map();
  let nextCb = 1;
  const plugin = (id, name, extra) => Object.assign({
    id, name, description: name + " description", enabled: true, default_size: [200, 140],
    min_size: [100, 80], max_size: [900, 700],
    resizable: true, desktop_item: null, add_label: "+ " + id, layout_priority: 10,
    source: "builtin", entry: null, version: "", author: "", api_version: 2,
    sources: [], local_services: [], trusted: true,
  }, extra || {});
  const widget = (id, kind, data) => ({ id, kind, x: 40, y: 60, data: data || {} });
  let scenes = [
    { id: "scene-1", name: "Work", count: 4, updated_at: 1711111111 },
    { id: "scene-2", name: "Focus", count: 2, updated_at: 1711112222 },
  ];
  let nextSceneId = 3;
  const settings = {
    gravity: 2600, bounce: 0.45, single_click: "drop", double_click: "launch",
    live2d_root: "", files_root: "C:\\\\Users\\\\erict\\\\OneDrive\\\\Desktop", disabled: [],
    stay_on_desktop: true, start_on_boot: false, animated_ratio: 100, animation_mode: "wave",
    float_amplitude: 6, float_period: 10, float_spread: 10, confirm_remove: true,
    viz_gain: 1, viz_fps: 30, sysmon_interval: 1000, palette_shortcut: "Ctrl+Alt+Space",
    hide_in_fullscreen: true, quiet_when_idle: true, idle_minutes: 10, root_confirmed: true,
  };
  const answer = async (cmd, args) => {
    switch (cmd) {
      case "floaty_get_settings": return settings;
      case "floaty_set_settings": {
        Object.assign(settings, args && args.settings ? args.settings : {});
        return settings;
      }
      case "floaty_undo_state": return { depth: 2, label: "delete" };
      case "floaty_plugins": return [
        plugin("note", "Note"), plugin("clock", "Clock"),
        plugin("app", "App", { desktop_item: { path_key: "target", noun: "app floatie", group: false } }),
        plugin("file", "File", { desktop_item: { path_key: "target", noun: "file floatie", group: false } }),
        plugin("folder", "Folder", { desktop_item: { path_key: "path", noun: "folder floatie", group: true } }),
        plugin("live2d", "Live2D", { resizable: false }),
        plugin("visualizer", "Visualizer"), plugin("sysmon", "System monitor"),
        plugin("countdown", "Countdown", { source: "installed", version: "1.0.0", author: "you", add_label: "+ countdown", trusted: true }),
        // one unapproved on purpose: the pane has to draw that path too, or the
        // "not approved" state is the one nobody ever renders
        plugin("trail", "Trail", { source: "installed", version: "1.0.0", author: "floaty", add_label: "+ trail", resizable: true, trusted: false }),
      ];
      case "floaty_list": return [
        widget("app-1", "app", { name: "Arc", target: "C:\\\\Arc.lnk", icon: "", pinned: true }),
        widget("file-2", "file", { name: "notes.txt", target: "C:\\\\notes.txt", icon: "" }),
        widget("folder-3", "folder", { name: "Games", path: "C:\\\\Games", items: [{ name: "A.lnk", target: "C:\\\\Games\\\\A.lnk", icon: "", is_dir: false }] }),
        widget("note-4", "note", { text: "hello" }),
        widget("clock-5", "clock", {}),
        widget("trail-6", "trail", { paths: [] }),
      ];
      case "floaty_pick_root": return settings.files_root;
      case "floaty_pick_live2d_root": return settings.live2d_root;
      case "floaty_scan_apps": return [
        { name: "Arc", path: "C:\\\\Arc.lnk", source: "Start Menu" },
        { name: "Visual Studio Code", path: "C:\\\\Code.lnk", source: "Desktop" },
      ];
      case "floaty_scan_models": return [{ name: "hiyori", path: "C:\\\\models\\\\hiyori", folder: "hiyori" }];
      case "floaty_uninstall_plugin": return { id: "countdown", files: 2, recycled_to: "C:\\\\plugins\\\\countdown" };
      // Mirrors diagnostics::Report: every field the real command returns, so a
      // field this stub forgot cannot pass here and break in the app.
      case "floaty_diagnostics": return {
        version: "0.1.1", mode: "floating", os: "windows x86_64", started_ms_ago: 4320000,
        log: {
          path: "C:\\\\Users\\\\erict\\\\AppData\\\\Roaming\\\\com.floaty.app\\\\floaty.log",
          bytes: 41230, rotated: 3,
          lines: [
            "[21:56:47.713] heartbeat: desktop-overlay visible",
            "[21:56:48.101] heartbeat: settings hidden",
            "[21:56:52.480] display: on",
            "[21:56:53.004] repair: desktop-overlay was hidden while the display is on",
          ],
        },
        store: { path: "C:\\\\Users\\\\erict\\\\AppData\\\\Roaming\\\\com.floaty.app\\\\floaty-store.json", bytes: 310414, backups: 2 },
        icons: { path: "C:\\\\Users\\\\erict\\\\AppData\\\\Roaming\\\\com.floaty.app\\\\icons", files: 42, bytes: 1887436 },
        records: 37,
        installed_plugins: ["countdown v1.0.0", "trail v1.0.0"],
        rejected_plugins: ["broken-note: plugin.json did not parse"],
        display: "on",
        heartbeats: [
          { label: "desktop-overlay", visibility: "visible", ms_ago: 900 },
          { label: "settings", visibility: "hidden", ms_ago: 2400 },
        ],
        repairs: [{ label: "desktop-overlay", attempts: 1 }],
        monitors: [
          { key: "\\\\\\\\.\\\\DISPLAY1", name: "\\\\\\\\.\\\\DISPLAY1", x: 0, y: 0, width: 2560, height: 1440, scale: 1.25, primary: true },
          { key: "\\\\\\\\.\\\\DISPLAY2", name: "\\\\\\\\.\\\\DISPLAY2", x: 2560, y: -720, width: 1920, height: 1080, scale: 1, primary: false },
        ],
        windows: [
          { label: "desktop-overlay", visible: true, x: 0, y: 0, width: 2560, height: 1440, layer: "desktop" },
          { label: "settings", visible: true, x: 320, y: 180, width: 760, height: 680, layer: "window" },
          { label: "palette", visible: false, x: 400, y: 200, width: 620, height: 420, layer: "window" },
        ],
      };
      case "floaty_open_log_folder": return null;
      case "floaty_rehome_floaties": return 0;
      case "floaty_palette_state": return {
        accelerator: settings.palette_shortcut, live: true, visible: false,
      };
      case "floaty_presence": return {
        hidden: false, quiet: false, reason: null, idle_ms: 42000,
        foreground: "1536x864 at 0,0", foreground_shell: false, foreground_ours: true,
        screens: [
          { label: "desktop-overlay", screen: "\\\\\\\\.\\\\DISPLAY1", hidden: false, quiet: false, reason: null },
        ],
        hide_in_fullscreen: true, quiet_when_idle: true, idle_minutes: 10,
      };
      case "floaty_sync_files": return { added: 0, removed: 0, refreshed: 0 };
      case "floaty_scene_list": return scenes.map((s) => ({ ...s }));
      case "floaty_scene_save": {
        const name = (args && args.name ? args.name : "").trim();
        if (!name) throw new Error("scene name cannot be empty");
        if (scenes.some((s) => s.name.toLowerCase() === name.toLowerCase())) {
          throw new Error("duplicate scene name");
        }
        const item = {
          id: "scene-" + (nextSceneId++),
          name,
          count: 6,
          updated_at: Math.floor(Date.now() / 1000),
        };
        scenes.push(item);
        return { ...item };
      }
      case "floaty_scene_update": {
        const id = args && args.id;
        const scene = scenes.find((s) => s.id === id);
        if (!scene) throw new Error("scene not found: " + id);
        scene.count = 6;
        scene.updated_at = Math.floor(Date.now() / 1000);
        return { ...scene };
      }
      case "floaty_scene_rename": {
        const id = args && args.id;
        const name = (args && args.name ? args.name : "").trim();
        if (!name) throw new Error("scene name cannot be empty");
        const scene = scenes.find((s) => s.id === id);
        if (!scene) throw new Error("scene not found: " + id);
        if (scenes.some((s) => s.id !== id && s.name.toLowerCase() === name.toLowerCase())) {
          throw new Error("duplicate scene name");
        }
        scene.name = name;
        scene.updated_at = Math.floor(Date.now() / 1000);
        return { ...scene };
      }
      case "floaty_scene_delete": {
        const id = args && args.id;
        const idx = scenes.findIndex((s) => s.id === id);
        if (idx === -1) throw new Error("scene not found: " + id);
        scenes.splice(idx, 1);
        return null;
      }
      case "floaty_scene_apply": {
        const id = args && args.id;
        const scene = scenes.find((s) => s.id === id);
        if (!scene) throw new Error("scene not found: " + id);
        if (id === "scene-2") {
          return { id: scene.id, name: scene.name, applied: 0, missing: 0 };
        }
        return { id: scene.id, name: scene.name, applied: scene.count, missing: 0 };
      }
      case "floaty_icon": return "";
      case "plugin:event|listen": return 1;
      case "plugin:event|emit": return null;
      case "plugin:event|emit_to": return null;
      case "floaty_log": return null;
      case "floaty_heartbeat": return null;
      case "plugin:dialog|message": return "remove";
      case "plugin:dialog|open": return null;
      case "plugin:dialog|confirm": return true;
      default: return null;
    }
  };
  window.__CALLS__ = [];
  window.__INVOCATIONS__ = [];
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: "settings" }, currentWebview: { label: "settings" } },
    transformCallback: (cb) => { const id = nextCb++; callbacks.set(id, cb); return id; },
    unregisterCallback: (id) => callbacks.delete(id),
    convertFileSrc: (p) => "http://asset.localhost/" + encodeURIComponent(p),
    invoke: async (cmd, args) => {
      window.__CALLS__.push(cmd);
      window.__INVOCATIONS__.push({ cmd, args: args ? JSON.parse(JSON.stringify(args)) : args });
      return answer(cmd, args);
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => undefined };
})()`;

const MEASURE = `(() => {
  const shown = (el) => el && el.offsetParent !== null;
  return {
    hint: document.querySelector(".set-hint, .pane-hint")?.textContent?.trim() ?? null,
    groups: [...document.querySelectorAll(".set-group-title")].map((e) => e.textContent.trim()),
    rows: [...document.querySelectorAll(".set-label, .slider-label")].map((e) => e.textContent.trim()),
    choices: [...document.querySelectorAll("select")].map((s) => s.value),
    sliders: [...document.querySelectorAll("input[type=range]")].map((s) => s.value),
    buttons: [...document.querySelectorAll("button")].filter(shown).map((b) => (b.textContent || "").trim()),
    switches: document.querySelectorAll(".set-switch input").length,
    cards: document.querySelectorAll(".set-item").length,
    lists: document.querySelectorAll(".set-list").length,
    horizontalOverflow: document.documentElement.scrollWidth - window.innerWidth,
    calls: [...new Set(window.__CALLS__ ?? [])],
  };
})()`;

const results = [];
const { skip, finish, problems } = probe("panes");

// The dev server has to answer before anything else is measured: pointed at a dead
// port, a probe renders blank panes and reports them as broken, when the truth is
// that there was nothing to look at. Exit 2 for that, and 1 for a page that drew
// wrong.
try {
  const alive = await fetch(base);
  if (!alive.ok) throw new Error(`HTTP ${alive.status}`);
} catch (err) {
  skip(`could not reach ${base} — is \`npm run dev\` running?\n  ${err.message}`);
}

// Nothing to look at is not the same as an app that is broken: exit 2 when the dev
// server (or Chrome) cannot be reached, so a failed probe never reads as a failed app.
let chrome;
try {
  chrome = await launchChrome({ inject: STUB, window: "760,680" });
} catch (err) {
  skip(`could not open ${base} — is \`npm run dev\` running?\n  ${err.message}`);
}

// One page, in the world the runtime drives: `until` for the wait, `takeErrors` for
// the noise filter this file used to reach past the runtime for, `shot` for the
// screenshot. `session` is what they are built on — a navigation is the only thing
// left that needs the socket.
const app = new App(chrome.port, [chrome.session]);
const session = app.page(0);

/**
 * Wait until the routed pane has actually rendered something.
 *
 * The shell puts the pane's own content into a host element; a pane that has drawn
 * has that host non-empty, and a pane that has thrown shows the error banner. Both
 * are "done". Failing that, wait for the host at all (an empty pane is a real
 * result, and the caller reports it as one).
 */
async function drawUntil(hash, url, { timeout = 30 } = {}) {
  const drawn = async () => {
    const state = await session
      .evaluate(
        `(() => {
           const body = document.querySelector(".set-pane-body");
           const groups = document.querySelectorAll(".set-group-title").length;
           const text = (body?.textContent ?? "").trim();
           return {
             drawn: groups > 0 || text.length > 40,
             hash: location.hash,
             calls: (window.__CALLS__ ?? []).length,
           };
         })()`,
      )
      .catch(() => null);
    return state?.drawn && state.hash === hash ? state : null;
  };
  const first = (await app.until(`${hash} to be drawn`, drawn, { timeout }).catch(drawn)) ?? false;
  if (first && first.drawn) return first;
  if (url) {
    // Cold Vite startup can drop or stall the very first navigation while optimizing deps.
    await session.send("Page.navigate", { url: `${url.split("#")[0]}&retry=1${hash}` });
    return (
      (await app.until(`${hash} to be drawn (retry)`, drawn, { timeout }).catch(drawn)) ?? false
    );
  }
  return first;
}

try {
  for (const pane of PANES) {
    // A query as well as the hash: `Page.navigate` between two urls that differ
    // only after `#` is a *same-document* navigation, so the pane would never be
    // rebuilt and the probe would measure the previous one.
    const paneUrl = `${base}/settings.html?pane=${pane}#/${pane}`;
    await session.send("Page.navigate", {
      url: paneUrl,
    });
    // Wait for the pane to *be* drawn, not for a stopwatch. A fixed delay measures
    // half-loaded pages: right after the module graph is re-transformed by the dev
    // server, four panes were once reported as "drew nothing" with no console error
    // and no invoke — the truth was that the probe looked too early, which is the
    // one way a probe teaches you to ignore it.
    await drawUntil(`#/${pane}`, paneUrl);
    const measured = await session.evaluate(MEASURE);
    const errors = app.takeErrors();
    if (shiny) {
      await app.shot(path.join(here, "out", `pane-${pane}.png`));
    }
    results.push({ pane, ...measured, errors });
  }

  // The pane must not redraw under a control the user is holding. This is the
  // "the window refreshes and jumps to the top while I drag a slider" report: a
  // store notification is forced with the store's own `loadSettings`, which
  // always notifies, and the check is that the focused slider and the scroll
  // survive it. The deferred draw must land once focus leaves.
  if (PANES.includes("motion")) {
    await session.send("Page.navigate", {
      url: `${base}/settings.html?pane=motion#/motion`,
    });
    await drawUntil("#/motion");
    const edit = await session.evaluate(`(async () => {
      const body = document.querySelector(".set-body");
      const slider = document.querySelector(".set-pane-body input[type=range]");
      slider.focus();
      // Focus first: focusing an element scrolls it into view, which would undo
      // a scroll set before it.
      body.scrollTop = 200;
      const before = body.scrollTop;
      // The page's own module URL (Vite can add a ?t= cache stamp), so this is
      // the same store instance the shell is subscribed to, not a second copy.
      const url = performance
        .getEntriesByType("resource")
        .map((entry) => entry.name)
        .find((name) => name.includes("/src/settings/store.ts"));
      const store = await import(url);
      await store.loadSettings();
      await new Promise((r) => setTimeout(r, 400));
      const kept = slider.isConnected && body.scrollTop === before;
      const focused = document.activeElement === slider;
      slider.blur();
      await new Promise((r) => setTimeout(r, 400));
      const after = document.querySelector(".set-pane-body input[type=range]");
      return {
        before,
        kept,
        focused,
        redrawn: !!after && after !== slider,
        after: body.scrollTop,
        height: body.clientHeight,
        content: body.scrollHeight,
      };
    })()`);
    const still =
      edit.kept && edit.focused && edit.redrawn && edit.after === edit.before && edit.before > 0;
    if (!still) problems.push("motion (scroll/focus)");
    console.log(
      `${still ? "ok  " : "FAIL"} motion   scroll/focus before=${edit.before} after=${edit.after} ` +
        `kept=${edit.kept} focused=${edit.focused} redrawn=${edit.redrawn} ` +
        `viewport=${edit.height} content=${edit.content}`,
    );
  }

  // The launcher key listens to real keys: click the field, press Ctrl+Alt+K,
  // and the page must save the accelerator, show it as Win-style text, and let
  // the field go. A synthetic KeyboardEvent would not prove the keydown path.
  if (PANES.includes("general")) {
    await session.send("Page.navigate", { url: `${base}/settings.html?pane=general#/general` });
    await drawUntil("#/general");
    await session.evaluate(`(() => {
      document.querySelector(".key-input").focus();
      return document.activeElement?.classList.contains("key-input");
    })()`);
    await session.key("ctrl+alt+k");
    await new Promise((r) => setTimeout(r, 400));
    const capture = await session.evaluate(`(() => {
      const field = document.querySelector(".key-input");
      const status = document.querySelector(".set-status");
      return {
        value: field?.value ?? null,
        focused: document.activeElement === field,
        status: status?.textContent ?? "",
      };
    })()`);
    const captured =
      capture.value === "Ctrl + Alt + K" &&
      !capture.focused &&
      capture.status.includes("is held by floaty");
    if (!captured) problems.push("general (key capture)");
    console.log(
      `${captured ? "ok  " : "FAIL"} general  key capture value=${JSON.stringify(capture.value)} ` +
        `focused=${capture.focused} status=${JSON.stringify(capture.status)}`,
    );
  }

  // Scenes pane: stateful CRUD, inline rename with real keys, apply, and inline confirmations.
  if (PANES.includes("scenes")) {
    await session.send("Page.navigate", { url: `${base}/settings.html?pane=scenes#/scenes` });
    await drawUntil("#/scenes");

    // Check initial state
    const initial = await session.evaluate(`(() => {
      const cards = [...document.querySelectorAll(".set-item")].map((c) => ({
        label: c.querySelector(".set-label")?.textContent?.trim(),
        sub: c.querySelector(".set-sub")?.textContent?.trim(),
      }));
      return {
        hasWork: cards.some((c) => c.label === "Work"),
        hasFocus: cards.some((c) => c.label === "Focus"),
      };
    })()`);

    // 1. Focused input survival on background reload (Requirement 4)
    const focusSurvives = await session.evaluate(`(async () => {
      const input = document.querySelector(".set-group input.search");
      if (!input) return false;
      input.focus();
      input.value = "PreserveMe";
      const url = performance
        .getEntriesByType("resource")
        .map((e) => e.name)
        .find((name) => name.includes("/src/settings/store.ts"));
      const store = await import(url);
      await store.reloadScenes();
      await new Promise((r) => setTimeout(r, 200));
      const kept = input.isConnected && document.activeElement === input && input.value === "PreserveMe";
      input.value = "";
      input.blur();
      return kept;
    })()`);

    // 2. Exercise Save: type "Reading" and click "save current layout"
    await session.evaluate(`(() => {
      const input = document.querySelector(".set-group input.search");
      if (input) {
        input.focus();
        input.value = "Reading";
        input.dispatchEvent(new Event("input", { bubbles: true }));
      }
    })()`);
    await session.evaluate(`(() => {
      const btn = [...document.querySelectorAll("button")].find((b) =>
        b.textContent.trim().includes("save current layout"),
      );
      btn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 300));

    // 3. Exercise Apply:
    // (a) Exact no-op on "Focus" (applied=0) -> reports "no layout changes were needed"
    await session.evaluate(`(() => {
      const focusCard = [...document.querySelectorAll(".set-item")].find((c) =>
        c.querySelector(".set-label")?.textContent?.trim() === "Focus",
      );
      const applyBtn = [...(focusCard?.querySelectorAll("button") ?? [])].find((b) =>
        b.textContent.trim() === "apply",
      );
      applyBtn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 300));
    const noOpStatus = await session.evaluate(
      `document.querySelector(".set-status")?.textContent?.trim() || ""`,
    );

    // (b) Layout change on "Work" (applied=4) -> reports "4 floaties changed"
    await session.evaluate(`(() => {
      const workCard = [...document.querySelectorAll(".set-item")].find((c) =>
        c.querySelector(".set-label")?.textContent?.trim() === "Work",
      );
      const applyBtn = [...(workCard?.querySelectorAll("button") ?? [])].find((b) =>
        b.textContent.trim() === "apply",
      );
      applyBtn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 300));
    const changedStatus = await session.evaluate(
      `document.querySelector(".set-status")?.textContent?.trim() || ""`,
    );

    // 4. Exercise Update with inline confirmation and cancel:
    // Click "update" on "Work" -> inline confirmation appears
    await session.evaluate(`(() => {
      const workCard = [...document.querySelectorAll(".set-item")].find((c) =>
        c.querySelector(".set-label")?.textContent?.trim() === "Work",
      );
      const updateBtn = [...(workCard?.querySelectorAll("button") ?? [])].find((b) =>
        b.textContent.trim() === "update",
      );
      updateBtn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 150));

    // Cancel overwrite first
    await session.evaluate(`(() => {
      const cancelBtn = [...document.querySelectorAll(".set-item button")].find((b) =>
        b.textContent.trim() === "cancel",
      );
      cancelBtn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 150));

    const updateCancelled = await session.evaluate(`(() => {
      const calls = window.__INVOCATIONS__ || [];
      return !calls.some((c) => c.cmd === "floaty_scene_update");
    })()`);

    // Re-open update and confirm overwrite
    await session.evaluate(`(() => {
      const workCard = [...document.querySelectorAll(".set-item")].find((c) =>
        c.querySelector(".set-label")?.textContent?.trim() === "Work",
      );
      const updateBtn = [...(workCard?.querySelectorAll("button") ?? [])].find((b) =>
        b.textContent.trim() === "update",
      );
      updateBtn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 150));

    await session.evaluate(`(() => {
      const confirmBtn = [...document.querySelectorAll("button")].find((b) =>
        b.textContent.trim() === "overwrite",
      );
      confirmBtn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 300));

    // 5. Exercise Rename with Escape cancel and real Enter key:
    // Click "rename" on "Work" -> cancel with Escape
    await session.evaluate(`(() => {
      const workCard = [...document.querySelectorAll(".set-item")].find((c) =>
        c.querySelector(".set-label")?.textContent?.trim() === "Work",
      );
      const renameBtn = [...(workCard?.querySelectorAll("button") ?? [])].find((b) =>
        b.textContent.trim() === "rename",
      );
      renameBtn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 150));

    await session.key("escape");
    await new Promise((r) => setTimeout(r, 150));

    const renameCancelled = await session.evaluate(`(() => {
      const renameInput = document.querySelector(".set-item input.search");
      const calls = window.__INVOCATIONS__ || [];
      return !renameInput && !calls.some((c) => c.cmd === "floaty_scene_rename");
    })()`);

    // Click "rename" again, type "Deep Work", commit with Enter key
    await session.evaluate(`(() => {
      const workCard = [...document.querySelectorAll(".set-item")].find((c) =>
        c.querySelector(".set-label")?.textContent?.trim() === "Work",
      );
      const renameBtn = [...(workCard?.querySelectorAll("button") ?? [])].find((b) =>
        b.textContent.trim() === "rename",
      );
      renameBtn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 150));

    await session.evaluate(`(() => {
      const renameInput = document.querySelector(".set-item input.search");
      if (renameInput) {
        renameInput.focus();
        renameInput.value = "Deep Work";
        renameInput.dispatchEvent(new Event("input", { bubbles: true }));
      }
    })()`);
    await session.key("enter");
    await new Promise((r) => setTimeout(r, 300));

    // 6. Exercise Delete with inline confirmation and cancel:
    // Click "delete" on "Focus" -> cancel first
    await session.evaluate(`(() => {
      const focusCard = [...document.querySelectorAll(".set-item")].find((c) =>
        c.querySelector(".set-label")?.textContent?.trim() === "Focus",
      );
      const deleteBtn = [...(focusCard?.querySelectorAll("button") ?? [])].find((b) =>
        b.textContent.trim() === "delete",
      );
      deleteBtn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 150));

    await session.evaluate(`(() => {
      const cancelBtn = [...document.querySelectorAll(".set-item button")].find((b) =>
        b.textContent.trim() === "cancel",
      );
      cancelBtn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 150));

    const deleteCancelled = await session.evaluate(`(() => {
      const calls = window.__INVOCATIONS__ || [];
      const focusCard = [...document.querySelectorAll(".set-item")].find((c) =>
        c.querySelector(".set-label")?.textContent?.trim() === "Focus",
      );
      return !!focusCard && !calls.some((c) => c.cmd === "floaty_scene_delete");
    })()`);

    // Click "delete" on "Focus" again -> confirm delete
    await session.evaluate(`(() => {
      const focusCard = [...document.querySelectorAll(".set-item")].find((c) =>
        c.querySelector(".set-label")?.textContent?.trim() === "Focus",
      );
      const deleteBtn = [...(focusCard?.querySelectorAll("button") ?? [])].find((b) =>
        b.textContent.trim() === "delete",
      );
      deleteBtn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 150));

    await session.evaluate(`(() => {
      const confirmCard = [...document.querySelectorAll(".set-item")].find((c) =>
        c.querySelector(".set-warn"),
      );
      const confirmDeleteBtn = confirmCard?.querySelector(".set-actions button.danger-btn");
      confirmDeleteBtn?.click();
    })()`);
    await new Promise((r) => setTimeout(r, 300));

    // 7. Assert invocations, no double-submit, and resulting visible state
    const verdict = await session.evaluate(`(() => {
      const calls = window.__INVOCATIONS__ || [];
      const saveCalls = calls.filter((c) => c.cmd === "floaty_scene_save");
      const applyCalls = calls.filter((c) => c.cmd === "floaty_scene_apply");
      const updateCalls = calls.filter((c) => c.cmd === "floaty_scene_update");
      const renameCalls = calls.filter((c) => c.cmd === "floaty_scene_rename");
      const deleteCalls = calls.filter((c) => c.cmd === "floaty_scene_delete");

      const cardLabels = [...document.querySelectorAll(".set-item .set-label")].map((l) =>
        l.textContent.trim(),
      );
      const statusText = document.querySelector(".set-status")?.textContent?.trim() || "";

      return {
        saveArg: saveCalls.length === 1 && saveCalls[0]?.args?.name === "Reading",
        applyArg:
          applyCalls.length === 2 &&
          applyCalls.some((c) => c?.args?.id === "scene-1") &&
          applyCalls.some((c) => c?.args?.id === "scene-2"),
        updateArg: updateCalls.length === 1 && updateCalls[0]?.args?.id === "scene-1",
        renameArg:
          renameCalls.length === 1 &&
          renameCalls[0]?.args?.id === "scene-1" &&
          renameCalls[0]?.args?.name === "Deep Work",
        deleteArg: deleteCalls.length === 1 && deleteCalls[0]?.args?.id === "scene-2",
        hasDeepWork: cardLabels.includes("Deep Work"),
        hasReading: cardLabels.includes("Reading"),
        noFocus: !cardLabels.includes("Focus"),
        statusText,
      };
    })()`);

    const noOpPassed = noOpStatus.includes("no layout changes were needed");
    const changedPassed = changedStatus.includes("4 floaties changed");

    const scenesPassed =
      initial.hasWork &&
      initial.hasFocus &&
      focusSurvives &&
      updateCancelled &&
      renameCancelled &&
      deleteCancelled &&
      verdict.saveArg &&
      verdict.applyArg &&
      verdict.updateArg &&
      verdict.renameArg &&
      verdict.deleteArg &&
      verdict.hasDeepWork &&
      verdict.hasReading &&
      verdict.noFocus &&
      noOpPassed &&
      changedPassed;

    if (!scenesPassed) problems.push("scenes (crud/interactions)");
    console.log(
      `${scenesPassed ? "ok  " : "FAIL"} scenes   save=${verdict.saveArg} apply=${verdict.applyArg} ` +
        `update=${verdict.updateArg} rename=${verdict.renameArg} delete=${verdict.deleteArg} ` +
        `deepWork=${verdict.hasDeepWork} reading=${verdict.hasReading} deletedFocus=${verdict.noFocus} ` +
        `focusSurvives=${focusSurvives} noOp=${noOpPassed} changed=${changedPassed}`,
    );
  }
} finally {
  chrome.stop();
}

for (const r of results) {
  const bad = r.errors.length > 0 || r.horizontalOverflow > 0 || r.groups.length === 0;
  // The verdict is counted here rather than through `check`, because this file's report
  // is the table below and the lines under it, not one line per pane.
  if (bad) problems.push(r.pane);
  console.log(
    `${bad ? "FAIL" : "ok  "} ${r.pane.padEnd(8)} groups=${r.groups.length} cards=${r.cards} ` +
      `buttons=${r.buttons.length} rows=${r.rows.length} overflow=${r.horizontalOverflow}`,
  );
  if (r.errors.length) for (const e of r.errors) console.log(`       ${e}`);
  if (r.horizontalOverflow > 0)
    console.log(`       ${r.horizontalOverflow}px wider than the window`);
  if (r.groups.length === 0) console.log(`       drew nothing: ${JSON.stringify(r.calls)}`);
}
if (process.argv.includes("--json")) console.log(JSON.stringify(results, null, 2));
console.log(
  problems.length === 0
    ? `\nall ${results.length} panes drew clean`
    : `\n${problems.length} pane(s) need a look`,
);
await finish();
