// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.fn();
const eventListeners = new Map<string, Set<(e: { payload: unknown }) => void>>();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
  convertFileSrc: (p: string) => `asset://${p}`,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, cb: (e: { payload: unknown }) => void) => {
    let set = eventListeners.get(name);
    if (!set) {
      set = new Set();
      eventListeners.set(name, set);
    }
    set.add(cb);
    return Promise.resolve(() => {
      set?.delete(cb);
    });
  }),
  emit: vi.fn(() => Promise.resolve()),
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    label: "desktop-overlay",
    scaleFactor: () => Promise.resolve(1),
    outerPosition: () => Promise.resolve({ x: 0, y: 0 }),
    setPosition: () => Promise.resolve(),
    setSize: () => Promise.resolve(),
    setAlwaysOnTop: () => Promise.resolve(),
    setSkipTaskbar: () => Promise.resolve(),
    close: () => Promise.resolve(),
  }),
  currentMonitor: () => Promise.resolve(null),
  PhysicalPosition: class {
    constructor(
      public x: number,
      public y: number,
    ) {}
  },
  PhysicalSize: class {
    constructor(
      public width: number,
      public height: number,
    ) {}
  },
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  confirm: vi.fn(() => Promise.resolve(true)),
}));

import { mountNote } from "./note";
import { mountVisualizer } from "./visualizer";
import { mountSysmon } from "./sysmon";
import { mountLauncher } from "./appicon";
import { mountFolder } from "./folder";
import { mountClock } from "./clock";
import { addPinMenu, closeActivePinMenu } from "./pinMenu";
import { loadPluginManifest } from "./pluginManifest";
import { watchMonitors } from "./geometry";
import type { WidgetRecord } from "./windowState";

function emitEvent(name: string, payload: unknown): void {
  const set = eventListeners.get(name);
  if (!set) return;
  for (const cb of Array.from(set)) {
    cb({ payload });
  }
}

async function flushMicrotasks(turns = 6): Promise<void> {
  for (let i = 0; i < turns; i += 1) {
    await Promise.resolve();
  }
}

const DEFAULT_SETTINGS = {
  gravity: 2600,
  bounce: 0.45,
  single_click: "nothing",
  double_click: "launch",
  live2d_root: "",
  files_root: "C:\\Desktop",
  disabled: [],
  stay_on_desktop: true,
  start_on_boot: false,
  animated_ratio: 100,
  animation_mode: "wave",
  float_amplitude: 6,
  float_period: 10,
  float_spread: 10,
  confirm_remove: false,
  viz_gain: 1,
  viz_fps: 30,
  sysmon_interval: 1000,
  palette_shortcut: "Ctrl+Alt+Space",
  hide_in_fullscreen: true,
  quiet_when_idle: true,
  idle_minutes: 10,
  root_confirmed: true,
};

let records = new Map<string, WidgetRecord>();

beforeEach(async () => {
  document.body.innerHTML = "";
  invokeMock.mockReset();
  records = new Map();

  // Provide minimal 2D canvas context so visualizer/sysmon draw paths run in happy-dom.
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(
    () =>
      ({
        clearRect: vi.fn(),
        fillRect: vi.fn(),
        beginPath: vi.fn(),
        moveTo: vi.fn(),
        lineTo: vi.fn(),
        closePath: vi.fn(),
        stroke: vi.fn(),
        fill: vi.fn(),
        arc: vi.fn(),
        createLinearGradient: vi.fn(() => ({ addColorStop: vi.fn() })),
        fillStyle: "",
        strokeStyle: "",
        lineWidth: 1,
        lineJoin: "round",
        globalAlpha: 1,
      }) as unknown as CanvasRenderingContext2D,
  );

  invokeMock.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case "floaty_get_settings":
        return Promise.resolve({ ...DEFAULT_SETTINGS });
      case "floaty_get_record": {
        const id = String(args?.["id"] ?? "");
        const rec = records.get(id);
        return Promise.resolve(rec ? JSON.parse(JSON.stringify(rec)) : null);
      }
      case "floaty_plugins":
        return Promise.resolve([
          {
            id: "app",
            name: "App",
            description: "",
            enabled: true,
            default_size: [92, 112],
            min_size: [60, 60],
            max_size: [400, 400],
            resizable: false,
            desktop_item: { path_key: "target", noun: "app floatie", group: false },
            add_label: null,
            layout_priority: 10,
            source: "builtin",
            entry: null,
            version: "",
            author: "",
            api_version: 5,
            sources: [],
            local_services: [],
            trusted: true,
          },
        ]);
      case "floaty_overlay_area":
        return Promise.resolve({
          index: 0,
          screen: {
            name: "DISPLAY1",
            primary: true,
            scale: 1,
            physical: { x: 0, y: 0, w: 1920, h: 1080 },
            logical: { x: 0, y: 0, w: 1920, h: 1080 },
          },
          desktop: { x: 0, y: 0, w: 1920, h: 1080 },
        });
      case "floaty_monitors":
        return Promise.resolve([{ x: 0, y: 0, w: 1920, h: 1080 }]);
      case "floaty_desktop_rect":
        return Promise.resolve({ x: 0, y: 0, w: 1920, h: 1080 });
      case "floaty_screens":
        return Promise.resolve([
          {
            key: "DISPLAY1",
            name: "DISPLAY1",
            physical: { x: 0, y: 0, w: 1920, h: 1080 },
            logical: { x: 0, y: 0, w: 1920, h: 1080 },
            scale: 1,
            primary: true,
          },
        ]);
      case "floaty_focus_state":
        return Promise.resolve({
          phase: "idle",
          running: false,
          remaining_secs: 0,
          focus_secs: 1500,
          break_secs: 300,
          rounds: 0,
        });
      default:
        return Promise.resolve(null);
    }
  });

  await loadPluginManifest();
  await watchMonitors();
  emitEvent("floaty-presence", { quiet: false, machine: { quiet: false } });
});

afterEach(() => {
  closeActivePinMenu();
  vi.restoreAllMocks();
});

describe("widget DOM lifecycles (happy-dom)", () => {
  it("note flushes pending unsaved text on dispose and ignores late loads after dispose", async () => {
    records.set("note-1", {
      id: "note-1",
      kind: "note",
      x: 100,
      y: 120,
      data: { text: "initial" },
    });
    const root = document.createElement("div");
    document.body.append(root);

    const dispose = mountNote(root, "note-1");
    await flushMicrotasks();

    const area = root.querySelector<HTMLTextAreaElement>("textarea.note-area");
    expect(area).not.toBeNull();
    expect(area?.getAttribute("aria-label")).toBe("Sticky note");
    expect(area?.value).toBe("initial");

    // Edit text and dispose before the 400ms debounce fires — must flush save immediately.
    area!.value = "edited before unmount";
    area!.dispatchEvent(new Event("input", { bubbles: true }));
    dispose();

    const saveCall = invokeMock.mock.calls.find(([cmd]) => cmd === "floaty_save");
    expect(saveCall).toBeDefined();
    expect((saveCall?.[1] as { record: WidgetRecord }).record.data["text"]).toBe(
      "edited before unmount",
    );

    // Immediate dispose before loadRecord settles must not attach a title bar.
    const root2 = document.createElement("div");
    document.body.append(root2);
    const disposeEarly = mountNote(root2, "note-1");
    disposeEarly();
    await flushMicrotasks();
    expect(root2.querySelector(".bar")).toBeNull();
  });

  it("visualizer tracks audio capture state across quiet/wake and never double-stops on dispose", async () => {
    records.set("viz-1", {
      id: "viz-1",
      kind: "visualizer",
      x: 80,
      y: 80,
      data: { w: 260, h: 110 },
    });
    const root = document.createElement("div");
    document.body.append(root);

    const dispose = mountVisualizer(root, "viz-1");
    await flushMicrotasks();

    const countCmd = (name: string) => invokeMock.mock.calls.filter(([c]) => c === name).length;
    expect(countCmd("floaty_audio_start")).toBe(1);
    expect(countCmd("floaty_audio_stop")).toBe(0);

    // Going quiet stops capture once; disposing while quiet must not double-stop.
    emitEvent("floaty-presence", { quiet: true, machine: { quiet: true } });
    await flushMicrotasks();
    expect(countCmd("floaty_audio_stop")).toBe(1);

    // Waking up restarts capture; disposing while active stops it once.
    emitEvent("floaty-presence", { quiet: false, machine: { quiet: false } });
    await flushMicrotasks();
    expect(countCmd("floaty_audio_start")).toBe(2);

    dispose();
    await flushMicrotasks();
    expect(countCmd("floaty_audio_stop")).toBe(2);

    // Disposing while already quiet does not underflow refcount.
    const root2 = document.createElement("div");
    document.body.append(root2);
    const dispose2 = mountVisualizer(root2, "viz-1");
    await flushMicrotasks();
    emitEvent("floaty-presence", { quiet: true, machine: { quiet: true } });
    await flushMicrotasks();
    const stopsBefore = countCmd("floaty_audio_stop");
    dispose2();
    await flushMicrotasks();
    expect(countCmd("floaty_audio_stop")).toBe(stopsBefore);
  });

  it("sysmon renders n/a for unavailable GPU and stops sampling cleanly without double-stop", async () => {
    records.set("sysmon-1", {
      id: "sysmon-1",
      kind: "sysmon",
      x: 200,
      y: 200,
      data: { w: 240, h: 160 },
    });
    const root = document.createElement("div");
    document.body.append(root);

    const dispose = mountSysmon(root, "sysmon-1");
    await flushMicrotasks();

    const countCmd = (name: string) => invokeMock.mock.calls.filter(([c]) => c === name).length;
    expect(countCmd("floaty_sysmon_start")).toBe(1);

    emitEvent("floaty-sysmon", {
      cpu: 35,
      gpu: -1,
      ram: 62,
      mem_used_mb: 16384,
      mem_total_mb: 32768,
    });
    expect(root.querySelector('[data-metric="gpu"] .sysmon-val')?.textContent).toBe("n/a");
    expect(root.querySelector('[data-metric="cpu"] .sysmon-val')?.textContent).toBe("35%");

    emitEvent("floaty-presence", { quiet: true, machine: { quiet: true } });
    await flushMicrotasks();
    const stopsAfterQuiet = countCmd("floaty_sysmon_stop");
    expect(stopsAfterQuiet).toBe(1);

    // Disposing while quiet must not emit a second stop.
    dispose();
    await flushMicrotasks();
    expect(countCmd("floaty_sysmon_stop")).toBe(stopsAfterQuiet);
  });

  it("pinMenu exposes ARIA menu semantics and cleans up rename listeners on Escape", () => {
    const wrap = document.createElement("div");
    document.body.append(wrap);
    const rec: WidgetRecord = {
      id: "app-1",
      kind: "app",
      x: 40,
      y: 40,
      data: { name: "Arc.lnk", target: "C:\\Desktop\\Arc.lnk" },
    };
    addPinMenu(wrap, () => rec);

    wrap.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    const menu = document.querySelector<HTMLElement>(".pin-menu");
    expect(menu).not.toBeNull();
    expect(menu?.getAttribute("role")).toBe("menu");
    const items = [...(menu?.querySelectorAll<HTMLElement>('[role="menuitem"]') ?? [])];
    expect(items.length).toBeGreaterThan(0);
    expect(items.every((el) => el.tabIndex === 0)).toBe(true);

    const renameBtn = items.find((el) => el.textContent === "Rename…");
    expect(renameBtn).toBeDefined();
    renameBtn!.click();

    const input = menu?.querySelector<HTMLInputElement>("input.pin-input");
    expect(input).not.toBeNull();
    expect(input?.getAttribute("aria-label")).toBe("New name");

    input!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(document.querySelector(".pin-menu")).toBeNull();
    // Active closer must have been cleared by closeMenu() so no leaked handle remains.
    expect(closeActivePinMenu()).toBe(false);
  });

  it("folder mounts with accessible controls and preserves collapsed coordinates on dispose", async () => {
    records.set("folder-1", {
      id: "folder-1",
      kind: "folder",
      x: 140,
      y: 180,
      data: {
        name: "Games",
        path: "C:\\Desktop\\Games",
        pinned: true,
        items: [
          { name: "Arc.lnk", target: "C:\\Desktop\\Games\\Arc.lnk", icon: "", is_dir: false },
        ],
      },
    });
    const root = document.createElement("div");
    document.body.append(root);

    const dispose = mountFolder(root, "folder-1");
    await flushMicrotasks();

    const removeBtn = root.querySelector<HTMLButtonElement>("button.launcher-x");
    expect(removeBtn?.type).toBe("button");
    expect(removeBtn?.getAttribute("aria-label")).toBe("Remove folder");

    window.dispatchEvent(new Event("beforeunload"));
    const saves = invokeMock.mock.calls.filter(([cmd]) => cmd === "floaty_save");
    expect(saves.length).toBeGreaterThanOrEqual(1);
    const savedRec = (saves[saves.length - 1]?.[1] as { record: WidgetRecord }).record;
    expect(savedRec.x).toBe(140);
    expect(savedRec.y).toBe(180);

    dispose();
  });

  it("appicon mounts accessible controls, formats .lnk display names, and cleans up on dispose", async () => {
    records.set("app-1", {
      id: "app-1",
      kind: "app",
      x: 60,
      y: 80,
      data: {
        name: "Visual Studio Code.lnk",
        target: "C:\\Desktop\\Visual Studio Code.lnk",
        pinned: true,
      },
    });
    const root = document.createElement("div");
    document.body.append(root);

    const listenersBefore = eventListeners.get("floaty-icon-refreshed")?.size ?? 0;
    const dispose = mountLauncher(root, "app-1", "app");
    await flushMicrotasks();

    const removeBtn = root.querySelector<HTMLButtonElement>("button.launcher-x");
    expect(removeBtn?.type).toBe("button");
    expect(removeBtn?.getAttribute("aria-label")).toBe("Remove item");
    expect(root.querySelector(".launcher-name")?.textContent).toBe("Visual Studio Code");
    expect(eventListeners.get("floaty-icon-refreshed")?.size ?? 0).toBe(listenersBefore + 1);

    dispose();
    await flushMicrotasks();
    expect(eventListeners.get("floaty-icon-refreshed")?.size ?? 0).toBe(listenersBefore);
  });

  it("clock renders shared focus state, toggles focus via IPC, and unsubscribes on dispose", async () => {
    records.set("clock-1", {
      id: "clock-1",
      kind: "clock",
      x: 300,
      y: 120,
      data: { w: 220, h: 240 },
    });
    const root = document.createElement("div");
    document.body.append(root);

    const listenersBefore = eventListeners.get("floaty-focus-changed")?.size ?? 0;
    const dispose = mountClock(root, "clock-1");
    await flushMicrotasks();

    expect(eventListeners.get("floaty-focus-changed")?.size ?? 0).toBe(listenersBefore + 1);
    emitEvent("floaty-focus-changed", {
      phase: "focus",
      running: true,
      remaining_secs: 1200,
      focus_secs: 1500,
      break_secs: 300,
      rounds: 2,
    });
    expect(root.querySelector(".pomo-time")?.textContent).toBe("20:00");
    expect(root.querySelector(".pomo-row button.pill")?.textContent).toBe("pause");

    root.querySelector<HTMLButtonElement>(".pomo-row button.pill")?.click();
    expect(invokeMock.mock.calls.some(([cmd]) => cmd === "floaty_focus_toggle")).toBe(true);

    dispose();
    await flushMicrotasks();
    expect(eventListeners.get("floaty-focus-changed")?.size ?? 0).toBe(listenersBefore);
  });
});
