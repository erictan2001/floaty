/**
 * The widget plugin contract.
 *
 * A plugin module owns *behaviour*: how to mount its widget, how to describe it
 * in the settings list, which rows it draws there. Everything else about a kind
 * — its display name, its size, its quick-add label, whether it is a desktop
 * item — comes from the backend manifest (`pluginManifest.ts`, backed by
 * `src-tauri/src/plugins.rs`), so those facts exist in exactly one place and
 * work the same for a plugin the user installed as for a built-in.
 *
 * Three ways a plugin gets here:
 *
 * 1. a built-in module in this folder, listed in `BUILTINS` below;
 * 2. a plugin the user installed, imported at runtime from
 *    `<app data>/plugins/<id>/index.js` (see `loadPlugins`);
 * 3. `registerPlugin()` by hand, for something that is neither.
 *
 * To add a built-in plugin: write the module, add it to `BUILTINS`, add the
 * matching entry to the Rust manifest. `npm run build` runs
 * `scripts/check-plugins.mjs`, which fails when the two id lists disagree.
 */

import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import * as floaty from "./lib";
import type { FloatSettings, MonitorArea, PinMenuOptions, WidgetRecord } from "./lib";
import { floatie } from "./floatie";
import { installStyles } from "./style";
import { installedEntries, loadPluginManifest } from "./pluginManifest";
import { notePlugin } from "./note";
import { clockPlugin } from "./clock";
import { appPlugin, filePlugin } from "./appicon";
import { folderPlugin } from "./folder";
import { live2dPlugin } from "./live2dPlugin";
import { visualizerPlugin } from "./visualizer";
import { sysmonPlugin } from "./sysmon";

export interface PluginRecord {
  id: string;
  kind?: string;
  x?: number;
  y?: number;
  data: Record<string, unknown>;
}

/**
 * What a plugin is handed at mount time. This is the supported surface: a
 * third-party plugin uses it instead of importing floaty's internals, so the
 * internals stay free to move.
 */
export interface WidgetApi {
  /** Call any backend command (`floaty_list`, `floaty_save`, ...). */
  invoke: typeof invoke;
  /** Append a line to floaty.log — the only way to debug inside the overlay. */
  log: (msg: string) => void;
  record: {
    load: (id: string) => Promise<WidgetRecord | undefined>;
    save: (rec: WidgetRecord) => Promise<void>;
  };
  /**
   * Make an element drag the widget around — the whole surface, or a title bar.
   * A press only counts as a drag after a few px of travel, so a widget that
   * also reacts to clicks (a tap to edit) still gets its click, and controls
   * inside the element (button, input, the resize grip) keep their behaviour.
   *
   * Pass the record: this also keeps the moved position saved. `enableDrag`
   * without that was the half-wired version — the widget followed the cursor and
   * then snapped back on the next launch.
   */
  enableDrag: (el: HTMLElement, rec: WidgetRecord, opts?: { threshold?: number }) => void;
  /**
   * Move the widget (handles the overlay slot and the hit rects). Pass
   * `{transient: true}` when the slot is only being stretched to catch the mouse —
   * a drawing surface, a page of slots — so the stretch is drawn and *not* stored
   * as the widget's place; the plain `setPos` that puts the panel back is what
   * stores the place again.
   *
   * `id` may be another floatie's: the documented use is arranging the whole
   * desktop from one widget. This floatie goes through its own session, so the
   * record it is drawn from is written too; a foreign one has no session on this
   * page, so it is the low-level move (and `record.save` writes the position).
   */
  setPos: (id: string, x: number, y: number, opts?: { transient?: boolean }) => void;
  /**
   * Resize the widget slot — the widget's own through its session, another's directly.
   * Pass `{transient: true}` when the slot is only being stretched to catch the
   * mouse — a drawing surface, a page of slots — so the size is drawn and not
   * written to the record; a plain `setSize` is a restore and is what stores the
   * widget's real size again.
   */
  setSize: (id: string, w: number, h: number, opts?: { transient?: boolean }) => void;
  /** Right-click menu with the standard floaty rows for this widget. Pass
   *  `options.rows` to add the plugin's own rows (see `PinMenuApi`). */
  addPinMenu: (
    wrap: HTMLElement,
    getRec: () => WidgetRecord | undefined,
    options?: PinMenuOptions,
  ) => void;
  /** Bottom-right drag grip that resizes and persists the record; its floor is the kind's `min_size`. */
  addResizeHandle: (wrap: HTMLElement, rec: WidgetRecord) => void;
  /** Remove the widget (asks first when the user enabled confirmation). */
  removeSelf: (rec: WidgetRecord) => Promise<void>;
  /** Current global settings. */
  settings: () => FloatSettings;
  /**
   * Re-run `cb` whenever the settings change, and once as soon as they are
   * loaded. This is how a widget follows the settings: it is the same path the
   * built-ins use, and it runs after floaty has updated its own cache.
   *
   * Do *not* register your own `listen("floaty-settings-changed")` instead:
   * floaty's cache updater and your handler are then two listeners on one event,
   * and yours can run with the values from before the change.
   */
  onSettings: (cb: () => void) => () => void;
  /** Load the settings once if nothing has yet. Not needed before `settings()`
   *  — that reads whatever is cached — and it tells you nothing about changes. */
  watchSettings: () => void;
  /** The caption rule the desktop uses for a name: `Arc.lnk` reads as `Arc`.
   *  Use it wherever your widget labels a file, so it matches its neighbours. */
  displayName: (name: string) => string;
  /** The desktop area this widget may live in. */
  monitorArea: () => Promise<MonitorArea>;

  // ---- apiVersion 2 ----
  // Additive. A manifest that says `"apiVersion": 1` gets the surface above and
  // nothing here: a plugin cannot come to depend on a member its own manifest says
  // it does not have.

  /** The api contract this build speaks. */
  apiVersion: number;
  /**
   * Say something in a Windows notification. Raised in Rust, so it costs you no
   * permission of your own — and it is the only way out of a widget the user will
   * notice while the desktop is covered by something else.
   */
  notify: (title: string, body?: string) => Promise<void>;
  /**
   * Run `fn` every `ms` while the widget is mounted. The timer belongs to the
   * widget: it is cleared when the widget is removed or remounted, so a plugin
   * cannot outlive its own widget by leaking one.
   */
  every: (id: string, ms: number, fn: () => void) => void;
  /** Run `fn` once, `ms` from now, unless the widget goes away first. */
  after: (id: string, ms: number, fn: () => void) => void;
  /**
   * Follow one of floaty's own events. Cleaned up with the widget, and returns a
   * function that stops listening early. See `PluginEventName` for the list.
   */
  on: (id: string, event: PluginEventName, fn: (payload: unknown) => void) => () => void;

  // ---- apiVersion 3 ----
  // Additive. Present only for an installed plugin that says 3 and declares a source, and
  // bound to that plugin's own kind.

  /**
   * The text of one of the `sources` the manifest declares, by name. Floaty fetches it, at
   * most once per the source's `every`; every call inside that time gets the same answer.
   * The address is the manifest's: the page cannot choose it.
   */
  source?: (name: string) => Promise<string>;

  // ---- apiVersion 4 ----
  // Additive. The production CSP refuses `<style>` elements created by a script, so
  // this is how a plugin carries CSS that works in the installed build as well as dev.

  /**
   * Install CSS for this widget. It is applied as a constructed stylesheet (which
   * `style-src` does not refuse) and removed when the widget goes away. Returns a
   * function that removes it early. `id` is the widget the styles belong to.
   */
  style: (id: string, css: string) => () => void;

  // ---- apiVersion 5 ----
  // Additive. Present only for an installed plugin that says 5 and declares `localServices`,
  // bound to that plugin's own kind and declared loopback service names (`127.0.0.1:<port>`).

  /**
   * Client for one of the loopback-only `localServices` declared in `plugin.json`, by name.
   * All traffic goes through Floaty's Rust loopback proxy without relaxing the webview CSP.
   */
  localService?: (name: string) => LocalServiceClient;
}

export interface LocalHttpRequestOptions {
  method?: string;
  headers?: Record<string, string>;
  body?: string | Record<string, unknown>;
}

export interface LocalHttpResponse {
  status: number;
  ok: boolean;
  headers: Record<string, string>;
  body: string;
  json: <T = unknown>() => T;
}

export interface LocalStreamEvent {
  event: string;
  data: string;
  id?: string;
}

export interface LocalStreamOptions {
  method?: string;
  headers?: Record<string, string>;
  body?: string | Record<string, unknown>;
  onEvent: (ev: LocalStreamEvent) => void;
  onError?: (err: string) => void;
  onClose?: () => void;
}

export interface LocalServiceClient {
  request: (path: string, opts?: LocalHttpRequestOptions) => Promise<LocalHttpResponse>;
  stream: (widgetId: string, path: string, opts: LocalStreamOptions) => Promise<() => void>;
  openInBrowser: (path?: string) => Promise<void>;
}

/** The events a plugin may listen for, and the app event each is forwarded from. */
export type PluginEventName =
  "settings" | "widget-updated" | "widget-removed" | "plugins-changed" | "display";

const FORWARDED: Array<[PluginEventName, string]> = [
  ["settings", "floaty-settings-changed"],
  ["widget-updated", "floaty-widget-updated"],
  ["widget-removed", "floaty-widget-removed"],
  ["plugins-changed", "floaty-plugins-changed"],
  ["display", "floaty-display-changed"],
];

/** What a widget owns: its timers, who is listening to what, its styles, and stream cleanups. */
interface Scope {
  timers: Set<number>;
  listeners: Map<PluginEventName, Set<(payload: unknown) => void>>;
  styles: Set<() => void>;
  cleanups: Set<() => void>;
}

const scopes = new Map<string, Scope>();

/**
 * The records this page has been handed, by id.
 *
 * The api is one object shared by every widget, so a call cannot tell from a
 * bare `id` whether it names the calling widget or another floatie — but a
 * plugin hands its record over twice (to `record.load`, and to `enableDrag` /
 * `addResizeHandle`) and those are the ids whose session exists on this page.
 * A session is per record and remembers nothing beyond it, so this is what a
 * call routes on: its own floatie goes through `floatie(rec)`, and anything
 * else is the low-level primitive. A remount replaces the entry, since a
 * session keeps the record it was made with and a fresh widget has a fresh one.
 */
const held = new Map<string, WidgetRecord>();

function sessionFor(id: string) {
  const rec = held.get(id);
  return rec ? floatie(rec) : undefined;
}

function scopeOf(id: string): Scope {
  let scope = scopes.get(id);
  if (!scope) {
    scope = { timers: new Set(), listeners: new Map(), styles: new Set(), cleanups: new Set() };
    scopes.set(id, scope);
  }
  return scope;
}

/**
 * Drop everything a widget owns: its timers and its listeners.
 *
 * Called when the widget goes away — removed, remounted, or its kind switched off
 * — because a timer a plugin started is otherwise a widget that never dies: it
 * keeps running after the thing that wanted it is gone, which is the shape of
 * every slow leak in a long-running desktop.
 */
export function clearWidgetScope(id: string): void {
  // The record goes with the widget: a record held for a floatie nobody is
  // drawing any more is a copy that goes stale the moment the real one is loaded.
  const rec = held.get(id);
  if (rec) {
    held.delete(id);
    floatie(rec).dispose();
  }
  const scope = scopes.get(id);
  if (!scope) return;
  for (const timer of scope.timers) window.clearInterval(timer);
  for (const remove of scope.styles) remove();
  for (const cleanup of Array.from(scope.cleanups)) cleanup();
  scopes.delete(id);
}

/** One forwarder per event name per window, not one per widget. */
const forwarding = new Set<PluginEventName>();

function ensureForwarded(name: PluginEventName): void {
  if (forwarding.has(name)) return;
  forwarding.add(name);
  const dispatch = (payload: unknown) => {
    for (const scope of scopes.values()) {
      const handlers = scope.listeners.get(name);
      if (!handlers) continue;
      for (const handler of handlers) {
        try {
          handler(payload);
        } catch (err) {
          widgetApi.log(`[plugin] a "${name}" listener threw: ${String(err)}`);
        }
      }
    }
  };
  // Settings must go through `onSettings` (never a second `listen("floaty-settings-changed")`)
  // so floaty's own settings cache is always updated before plugin handlers run.
  if (name === "settings") {
    let initial = true;
    floaty.onSettings(() => {
      if (initial) {
        initial = false;
        return;
      }
      dispatch(floaty.currentSettings());
    });
    return;
  }
  const source = FORWARDED.find(([pluginName]) => pluginName === name)?.[1];
  if (!source) return;
  void listen(source, (event) => {
    dispatch(event.payload);
  }).catch((e: unknown) => widgetApi.log(`[plugin] could not follow "${name}": ${String(e)}`));
}

interface RawLocalHttpResponse {
  status: number;
  headers: Record<string, string>;
  body: string;
}

interface RawLocalStreamPayload {
  streamId: string;
  event?: string;
  data?: string;
  id?: string;
  error?: string;
  status?: number;
  closed?: boolean;
}

interface LocalStreamEntry {
  onEvent: (ev: LocalStreamEvent) => void;
  onError?: (err: string) => void;
  onClose?: () => void;
  detachScope: () => void;
}

/** One global listener for `"floaty-local-stream"`, routing frames by `streamId`. */
const localStreams = new Map<string, LocalStreamEntry>();
const pendingStreamPayloads = new Map<string, RawLocalStreamPayload[]>();
let inFlightStreamOpens = 0;
let localStreamListening: Promise<void> | undefined;

function dispatchLocalStreamPayload(payload: RawLocalStreamPayload): void {
  const entry = localStreams.get(payload.streamId);
  if (!entry) {
    if (inFlightStreamOpens > 0) {
      let queue = pendingStreamPayloads.get(payload.streamId);
      if (!queue) {
        queue = [];
        pendingStreamPayloads.set(payload.streamId, queue);
      }
      queue.push(payload);
    }
    return;
  }
  if (payload.error !== undefined) {
    localStreams.delete(payload.streamId);
    entry.detachScope();
    try {
      entry.onError?.(payload.error);
    } catch (err) {
      widgetApi.log(`[plugin] a local stream error handler threw: ${String(err)}`);
    }
    return;
  }
  if (payload.closed) {
    localStreams.delete(payload.streamId);
    entry.detachScope();
    try {
      entry.onClose?.();
    } catch (err) {
      widgetApi.log(`[plugin] a local stream close handler threw: ${String(err)}`);
    }
    return;
  }
  try {
    entry.onEvent({
      event: payload.event ?? "message",
      data: payload.data ?? "",
      ...(payload.id !== undefined ? { id: payload.id } : {}),
    });
  } catch (err) {
    widgetApi.log(`[plugin] a local stream event handler threw: ${String(err)}`);
  }
}

function ensureLocalStreamListener(): Promise<void> {
  localStreamListening ??= listen<RawLocalStreamPayload>("floaty-local-stream", (event) => {
    const payload = event.payload;
    if (!payload || typeof payload.streamId !== "string") return;
    dispatchLocalStreamPayload(payload);
  })
    .then(() => undefined)
    .catch((e: unknown) => {
      localStreamListening = undefined;
      widgetApi.log(`[plugin] could not follow local streams: ${String(e)}`);
      throw e;
    });
  return localStreamListening;
}

function prepareLocalBody(
  headers: Record<string, string> | undefined,
  body: string | Record<string, unknown> | undefined,
): { headers?: Record<string, string>; body?: string } {
  if (body === undefined) {
    return headers ? { headers: { ...headers } } : {};
  }
  if (typeof body === "string") {
    return headers ? { headers: { ...headers }, body } : { body };
  }
  const nextHeaders: Record<string, string> = headers ? { ...headers } : {};
  const hasContentType = Object.keys(nextHeaders).some((k) => k.toLowerCase() === "content-type");
  if (!hasContentType) {
    nextHeaders["content-type"] = "application/json";
  }
  return { headers: nextHeaders, body: JSON.stringify(body) };
}

function createLocalServiceClient(
  kind: string,
  service: string,
  invokeScoped: typeof invoke,
): LocalServiceClient {
  return {
    request: async (path, opts) => {
      const prepared = prepareLocalBody(opts?.headers, opts?.body);
      const raw = await invokeScoped<RawLocalHttpResponse>("floaty_local_request", {
        kind,
        service,
        method: opts?.method ?? "GET",
        path,
        headers: prepared.headers,
        body: prepared.body,
      });
      return {
        status: raw.status,
        ok: raw.status >= 200 && raw.status < 300,
        headers: raw.headers,
        body: raw.body,
        json: <T = unknown>() => JSON.parse(raw.body) as T,
      };
    },
    stream: async (widgetId, path, opts) => {
      const scope = scopeOf(widgetId);
      let closed = false;
      let streamId: string | undefined;

      const close = (): void => {
        if (closed) return;
        closed = true;
        scope.cleanups.delete(close);
        if (streamId !== undefined) {
          const id = streamId;
          streamId = undefined;
          localStreams.delete(id);
          pendingStreamPayloads.delete(id);
          void Promise.resolve(invokeScoped("floaty_local_stream_close", { streamId: id })).catch(
            () => undefined,
          );
        }
      };

      scope.cleanups.add(close);
      try {
        await ensureLocalStreamListener();
      } catch (err) {
        scope.cleanups.delete(close);
        throw err;
      }
      if (closed) return close;

      const prepared = prepareLocalBody(opts.headers, opts.body);
      inFlightStreamOpens += 1;
      let openedId: string;
      try {
        openedId = await invokeScoped<string>("floaty_local_stream_open", {
          kind,
          service,
          method: opts.method,
          path,
          headers: prepared.headers,
          body: prepared.body,
        });
      } catch (err) {
        inFlightStreamOpens -= 1;
        if (inFlightStreamOpens === 0) pendingStreamPayloads.clear();
        scope.cleanups.delete(close);
        throw err;
      }

      if (closed) {
        inFlightStreamOpens -= 1;
        pendingStreamPayloads.delete(openedId);
        if (inFlightStreamOpens === 0) pendingStreamPayloads.clear();
        void Promise.resolve(
          invokeScoped("floaty_local_stream_close", { streamId: openedId }),
        ).catch(() => undefined);
        return close;
      }

      streamId = openedId;
      localStreams.set(openedId, {
        onEvent: opts.onEvent,
        onError: opts.onError,
        onClose: opts.onClose,
        detachScope: () => {
          closed = true;
          streamId = undefined;
          scope.cleanups.delete(close);
        },
      });
      inFlightStreamOpens -= 1;

      const buffered = pendingStreamPayloads.get(openedId);
      pendingStreamPayloads.delete(openedId);
      if (inFlightStreamOpens === 0) pendingStreamPayloads.clear();
      if (buffered) {
        for (const payload of buffered) {
          dispatchLocalStreamPayload(payload);
        }
      }
      return close;
    },
    openInBrowser: async (path?: string) => {
      await invokeScoped("floaty_open_local_service", { kind, service, path });
    },
  };
}

export interface WidgetControlContext {
  /** Safely run an asynchronous backend invocation with error reporting */
  safe: <T>(label: string, fn: () => Promise<T>) => Promise<T | undefined>;
  /** Request refreshing the widget list on the settings page */
  refreshWidgets: () => Promise<void>;
  /** Show an error banner in settings */
  showError: (msg: string) => void;
}

export interface PluginSettingsContext {
  /** Get current global floating settings */
  getSettings: () => FloatSettings;
  /**
   * A fresh row bound to a shared setting — `gravity`, `bounce`, one of the
   * names in `settings/params.ts` — to drop into the plugin's card. Returns
   * `undefined` for a name this build does not have, so a plugin asking for a
   * setting that has been renamed draws nothing instead of an empty row.
   *
   * Rows that apply to every desktop item (motion, click behaviour) also have a
   * home in the Motion tab; ask for one here only when the plugin's own card is
   * the better place for it.
   */
  getSharedRow: (name: string) => HTMLElement | undefined;
  /** Safely run an asynchronous backend invocation with error reporting */
  safe: <T>(label: string, fn: () => Promise<T>) => Promise<T | undefined>;
  /** Show an error banner in settings */
  showError: (msg: string) => void;
  /** Request refreshing the widget list on the settings page */
  refreshWidgets: () => Promise<void>;
  /** Save modified global settings */
  updateSettings: (patch: Partial<FloatSettings>, opts?: { now?: boolean }) => Promise<void>;
}

export interface FloatyPlugin {
  /** Unique plugin identifier, matching the id in the Rust manifest */
  readonly kind: string;
  /**
   * Mount the widget DOM into the container for the given record ID. `api` is
   * the supported surface for talking to floaty; built-ins may also import
   * `./lib` directly, third-party plugins should not.
   */
  mount: (
    root: HTMLElement,
    id: string,
    api: WidgetApi,
  ) => void | (() => void) | Promise<void | (() => void)>;
  /** Detail summary shown in the "On your desktop" list (or undefined for just the ID) */
  describe?: (rec: PluginRecord) => string | undefined;
  /** Optional custom controls to insert into the widget's card in "On your desktop" */
  renderWidgetControls?: (
    card: HTMLElement,
    rec: PluginRecord,
    ctx: WidgetControlContext,
    deleteBtn: HTMLElement,
  ) => void | Promise<void>;
  /** Optional custom rows or controls appended to the plugin's card in the Plugins tab */
  renderSettings?: (card: HTMLElement, ctx: PluginSettingsContext) => void | Promise<void>;
}

/**
 * The plugin contract this build hands out. Must match `PLUGIN_API_VERSION` in
 * `src-tauri/src/plugins.rs` — `scripts/check-plugins.mjs` reads both and fails
 * when they drift.
 */
export const WIDGET_API_VERSION = 5;

/** The api object handed to every `mount`. */
export const widgetApi: WidgetApi = {
  invoke,
  log: (msg: string) => {
    void invoke("floaty_log", { msg }).catch(() => undefined);
  },
  record: {
    load: async (id) => {
      const rec = await floaty.loadRecord(id);
      if (rec) held.set(rec.id, rec);
      return rec;
    },
    save: floaty.saveRecord,
  },
  enableDrag: (el, rec, opts) => {
    held.set(rec.id, rec);
    floatie(rec).attachDrag(el, opts);
    // a window-mode drag is the window manager's, so the record is written by
    // `watch` — without it the widget follows the cursor and snaps back
    floatie(rec).watch();
  },
  setPos: (id, x, y, opts) => {
    const own = sessionFor(id);
    if (own) {
      own.place(x, y, { transient: opts?.transient });
      return;
    }
    // another floatie's: this page has no record for it, so there is no session to
    // place. The widget is drawn from its own record on the other side, and the
    // plugin writes that with `record.save` — a record invented here would be a
    // copy the moment the real one is mounted.
    floaty.setWidgetPos(id, x, y, 1);
  },
  setSize: (id, w, h, opts) => {
    const own = sessionFor(id);
    if (own) {
      own.size(w, h, undefined, { transient: opts?.transient });
      return;
    }
    // another floatie's, for the same reason as `setPos`
    floaty.setWidgetSize(id, w, h, 1);
  },
  addPinMenu: floaty.addPinMenu,
  addResizeHandle: (wrap, rec) => {
    held.set(rec.id, rec);
    floatie(rec).resizeHandle(wrap);
  },
  removeSelf: floaty.removeSelf,
  settings: floaty.currentSettings,
  onSettings: floaty.onSettings,
  watchSettings: floaty.watchSettings,
  displayName: floaty.displayName,
  monitorArea: floaty.monitorArea,
  apiVersion: WIDGET_API_VERSION,
  notify: async (title: string, body = "") => {
    await invoke("floaty_notify", { title, body });
  },
  every: (id, ms, fn) => {
    const scope = scopeOf(id);
    scope.timers.add(window.setInterval(fn, ms));
  },
  after: (id, ms, fn) => {
    const scope = scopeOf(id);
    const timer = window.setTimeout(() => {
      scope.timers.delete(timer);
      fn();
    }, ms);
    scope.timers.add(timer);
  },
  on: (id, event, fn) => {
    const scope = scopeOf(id);
    let handlers = scope.listeners.get(event);
    if (!handlers) {
      handlers = new Set();
      scope.listeners.set(event, handlers);
    }
    handlers.add(fn);
    ensureForwarded(event);
    return () => {
      handlers?.delete(fn);
    };
  },
  style: (id, css) => {
    const scope = scopeOf(id);
    const remove = installStyles(css);
    scope.styles.add(remove);
    return () => {
      scope.styles.delete(remove);
      remove();
    };
  },
};

/**
 * The surface a manifest that says `"apiVersion": 4` gets: this build's members,
 * labelled 4. `localService` is apiVersion 5, so it refuses.
 */
const v4Api: WidgetApi = { ...widgetApi, apiVersion: 4, localService: refuse("localService", 5) };

/**
 * The surface a manifest that says `"apiVersion": 3` gets: this build's members,
 * labelled 3. `style` is apiVersion 4 and `localService` is 5, so both refuse.
 */
const v3Api: WidgetApi = {
  ...widgetApi,
  apiVersion: 3,
  style: refuse("style", 4),
  localService: refuse("localService", 5),
};

/**
 * The surface a manifest that says `"apiVersion": 2` gets: this build's members, labelled 2.
 * `source` is apiVersion 3, `style` is 4 and `localService` is 5.
 */
const v2Api: WidgetApi = {
  ...widgetApi,
  apiVersion: 2,
  source: refuse("source", 3),
  style: refuse("style", 4),
  localService: refuse("localService", 5),
};

/**
 * The surface a manifest that says `"apiVersion": 1` gets.
 *
 * The newer members are there but refuse: a plugin that calls one is told what to
 * put in its manifest, which is more use than "api.every is not a function".
 */
const legacyApi: WidgetApi = {
  ...widgetApi,
  apiVersion: 1,
  notify: refuse("notify"),
  every: refuse("every"),
  after: refuse("after"),
  on: refuse("on"),
  source: refuse("source", 3),
  style: refuse("style", 4),
  localService: refuse("localService", 5),
};

function refuse(what: string, version = 2): (...args: unknown[]) => never {
  return () => {
    throw new Error(`api.${what} needs "apiVersion": ${version} in plugin.json`);
  };
}

/**
 * The built-in plugins, in the order the settings window lists them. This is the
 * single list — the registry is derived from it.
 */
const BUILTINS: FloatyPlugin[] = [
  notePlugin,
  clockPlugin,
  appPlugin,
  filePlugin,
  folderPlugin,
  live2dPlugin,
  visualizerPlugin,
  sysmonPlugin,
];

/**
 * Convenience allowlist passed to third-party plugins via `api.invoke`.
 * Note: approved third-party plugins execute inside Floaty's own webview realm rather than
 * an OS-isolated sandbox; `ALLOWED_PLUGIN_COMMANDS` restricts only the normal `api.invoke` helper.
 */
export const ALLOWED_PLUGIN_COMMANDS: ReadonlySet<string> = new Set([
  "floaty_log",
  "floaty_get_record",
  "floaty_save",
  "floaty_get_settings",
  "floaty_list",
  "floaty_plugins",
  "floaty_refresh",
  "floaty_monitors",
  "floaty_desktop_rect",
  "floaty_screens",
  "floaty_overlay_area",
  "floaty_update_hit_rects",
  "floaty_heartbeat",
]);

/** Wrap an API surface with access controls for third-party plugins. */
export function createScopedPluginApi(kind: string, baseApi: WidgetApi): WidgetApi {
  const scopedInvoke = async <T>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
    if (!ALLOWED_PLUGIN_COMMANDS.has(cmd)) {
      const msg = `[security] Plugin "${kind}" is not permitted to invoke command "${cmd}"`;
      void Promise.resolve(baseApi.invoke("floaty_log", { msg })).catch(() => undefined);
      throw new Error(msg);
    }
    return baseApi.invoke<T>(cmd, args);
  };

  return {
    ...baseApi,
    invoke: scopedInvoke as typeof invoke,
    log: (msg: string) => {
      void Promise.resolve(baseApi.invoke("floaty_log", { msg: `[plugin:${kind}] ${msg}` })).catch(
        () => undefined,
      );
    },
  };
}

/** The api to hand a plugin of this kind: the surface its manifest promised. */
export function pluginApi(kind: string, widgetId?: string): WidgetApi {
  const entry = installedEntries().find((candidate) => candidate.id === kind);
  const version = entry?.api_version ?? WIDGET_API_VERSION;
  const base =
    version >= 5
      ? widgetApi
      : version === 4
        ? v4Api
        : version === 3
          ? v3Api
          : version === 2
            ? v2Api
            : legacyApi;
  const isBuiltin = BUILTINS.some((p) => p.kind === kind);
  if (!isBuiltin) {
    let scoped = createScopedPluginApi(kind, base);
    if (widgetId) {
      const ownerId = widgetId;
      const scope = scopeOf(ownerId);
      scoped = {
        ...scoped,
        record: {
          load: async (id) => {
            const rec = await floaty.loadRecord(id);
            // Only hold the plugin widget's own record so loading foreign floaties
            // (e.g. trail arranging icons) never hijacks or disposes their sessions.
            if (rec && rec.id === ownerId) held.set(rec.id, rec);
            return rec;
          },
          save: floaty.saveRecord,
        },
        onSettings: (cb) => {
          const off = floaty.onSettings(cb);
          scope.cleanups.add(off);
          return () => {
            scope.cleanups.delete(off);
            off();
          };
        },
      };
    }
    // a source is named by the manifest, so the member exists only for a plugin that declares one
    if (version >= 3 && entry && entry.sources.length > 0) {
      scoped = {
        ...scoped,
        source: (name: string) => base.invoke<string>("floaty_source", { kind, name }),
      };
    }
    if (version >= 5 && entry && entry.local_services.length > 0) {
      const declared = entry.local_services;
      scoped = {
        ...scoped,
        localService: (name: string) => {
          if (!declared.includes(name)) {
            throw new Error(`${kind} declares no local service named "${name}" in plugin.json`);
          }
          return createLocalServiceClient(kind, name, base.invoke);
        },
      };
    }
    return scoped;
  }
  return base;
}

const registry = new Map<string, FloatyPlugin>();

for (const plugin of BUILTINS) {
  register(plugin);
}

function register(plugin: FloatyPlugin): void {
  if (!plugin.kind || !plugin.mount) {
    throw new Error(`plugin registration: ${JSON.stringify(plugin)} needs a kind and a mount`);
  }
  if (registry.has(plugin.kind)) {
    throw new Error(`plugin registration: duplicate kind "${plugin.kind}"`);
  }
  registry.set(plugin.kind, plugin);
}

/** Register a plugin that is not in `BUILTINS` (used by the loader). */
export function registerPlugin(plugin: FloatyPlugin): void {
  register(plugin);
}

export function pluginFor(kind: string): FloatyPlugin | undefined {
  return registry.get(kind);
}

export function allPlugins(): readonly FloatyPlugin[] {
  return Array.from(registry.values());
}

/** Kinds the frontend can mount, for the manifest cross-check. */
export function pluginKinds(): string[] {
  return Array.from(registry.keys());
}

let loaded: Promise<void> | undefined;

/**
 * Fetch the plugin manifest and import every installed plugin's module.
 *
 * Runs once per window (the promise is shared); call it before mounting
 * anything, since a widget whose kind comes from an installed plugin has no
 * module until this resolves. A plugin that fails to import is logged and
 * skipped — a broken plugin must not keep the desktop from coming up.
 */
export function loadPlugins(): Promise<void> {
  loaded ??= (async () => {
    await loadPluginManifest();
    for (const entry of installedEntries()) {
      if (registry.has(entry.id)) continue;
      // Unapproved code is not imported at all. A plugin is approved when it is
      // installed from an archive (that dialog shows what is in it, who wrote it
      // and what it replaces) or from the Plugins tab afterwards; a folder that
      // appeared by some other route is not, and neither is one whose files changed
      // since it was approved.
      if (!entry.trusted) {
        widgetApi.log(`[plugin] ${entry.id} is not approved — approve it in the Plugins tab`);
        continue;
      }
      try {
        const module = (await import(/* @vite-ignore */ convertFileSrc(entry.entry!))) as {
          default?: Partial<FloatyPlugin>;
        };
        const plugin = module.default;
        if (!plugin || typeof plugin.mount !== "function") {
          throw new Error("the module's default export needs a mount() function");
        }
        register({ ...plugin, kind: entry.id } as FloatyPlugin);
        widgetApi.log(`[plugin] ${entry.id} loaded (${entry.name} ${entry.version})`);
      } catch (err) {
        widgetApi.log(`[plugin] ${entry.id} failed to load: ${String(err)}`);
      }
    }
  })();
  return loaded;
}
