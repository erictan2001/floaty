import { describe, expect, it, vi } from "vitest";

const listeners = new Map<string, (e: { payload: unknown }) => void>();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(() => Promise.resolve(undefined)),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, cb: (e: { payload: unknown }) => void) => {
    listeners.set(name, cb);
    return Promise.resolve(() => {
      listeners.delete(name);
    });
  }),
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    label: "desktop-overlay",
    setSkipTaskbar: () => Promise.resolve(),
  }),
}));

if (typeof window === "undefined") {
  (globalThis as unknown as { window: unknown }).window = {
    innerWidth: 1920,
    innerHeight: 1080,
    location: { hash: "", pathname: "" },
    dispatchEvent: () => true,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
  };
}
if (typeof CustomEvent === "undefined") {
  (globalThis as unknown as { CustomEvent: unknown }).CustomEvent = class {
    constructor(
      public type: string,
      public init?: { detail?: unknown },
    ) {}
  };
}

import { overlaySlots } from "./slots";
import { watchMonitors } from "./geometry";
import { applyFloatieAnimation } from "./theme";

function fakeElement(classes: string[] = []): HTMLElement {
  const set = new Set(classes);
  const styles = new Map<string, string>();
  const children: HTMLElement[] = [];
  const el = {
    classList: {
      add: (...c: string[]) => c.forEach((x) => set.add(x)),
      remove: (...c: string[]) => c.forEach((x) => set.delete(x)),
      contains: (c: string) => set.has(c),
    },
    style: {
      setProperty: (k: string, v: string) => styles.set(k, v),
      getPropertyValue: (k: string) => styles.get(k) ?? "",
    },
    dataset: {} as Record<string, string>,
    querySelector: (selector: string) => {
      const want = selector.split(",").map((s) => s.trim().replace(/^\./, ""));
      return children.find((c) => want.some((w) => c.classList.contains(w))) ?? null;
    },
    _addChild: (c: HTMLElement) => children.push(c),
  };
  return el as unknown as HTMLElement;
}

describe("theme animation & idle quiet presence", () => {
  it("re-applies anim-static to inner .launcher/.folder elements when presence becomes quiet", async () => {
    await watchMonitors();

    const launcher = fakeElement(["launcher"]);
    const slotEl = fakeElement(["slot"]);
    (slotEl as unknown as { _addChild: (c: HTMLElement) => void })._addChild(launcher);

    const nonIconSlotEl = fakeElement(["slot"]);
    const clockChild = fakeElement(["clock"]);
    (nonIconSlotEl as unknown as { _addChild: (c: HTMLElement) => void })._addChild(clockChild);

    overlaySlots.set("app-1", {
      id: "app-1",
      kind: "app",
      x: 100,
      y: 100,
      w: 100,
      h: 100,
      element: slotEl,
    });
    overlaySlots.set("clock-1", {
      id: "clock-1",
      kind: "clock",
      x: 200,
      y: 200,
      w: 220,
      h: 120,
      element: nonIconSlotEl,
    });

    try {
      applyFloatieAnimation(launcher, "app-1", { x: 100, y: 100 });
      expect(launcher.classList.contains("anim-wave")).toBe(true);

      listeners.get("floaty-presence")?.({ payload: { quiet: true, machine: { quiet: true } } });
      expect(launcher.classList.contains("anim-static")).toBe(true);
      expect(launcher.classList.contains("anim-wave")).toBe(false);
      // Non-icon slots remain untouched
      expect(nonIconSlotEl.classList.contains("anim-static")).toBe(false);
      expect(clockChild.classList.contains("anim-static")).toBe(false);

      listeners.get("floaty-presence")?.({ payload: { quiet: false, machine: { quiet: false } } });
      expect(launcher.classList.contains("anim-wave")).toBe(true);
      expect(launcher.classList.contains("anim-static")).toBe(false);
    } finally {
      overlaySlots.delete("app-1");
      overlaySlots.delete("clock-1");
    }
  });
});
