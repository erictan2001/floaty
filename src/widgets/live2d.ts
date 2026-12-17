import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import * as PIXI from "pixi.js";
import "@pixi/unsafe-eval";
import { Live2DModel, MotionPriority } from "pixi-live2d-display";
import { BASE_H, BASE_W, boxFor, fitInside, scaleForBox } from "./live2dBounds";
// live2dPlugin imports this module lazily, so this is not a cycle in practice:
// by the time a widget mounts, the plugin module is fully evaluated.
import { addModelMenuRow } from "./live2dPlugin";

// Expose PIXI and register ticker so pixi-live2d-display can resolve classes
Live2DModel.registerTicker(PIXI.Ticker);
(window as unknown as { PIXI?: unknown }).PIXI = PIXI;
import {
  addPinMenu,
  appWin,
  currentSettings,
  debounce,
  ensureLive2DCore,
  isOverlayMode,
  loadRecord,
  monitorArea,
  notifyDragging,
  onPresenceChange,
  overlaySlots,
  presenceIsQuiet,
  refreshSettings,
  removeSelf,
  saveRecord,
  toWindow,
  watchPluginEnabled,
  type MonitorArea,
  type WidgetRecord,
} from "./lib";
import { floatie } from "./floatie";

type L2DModel = Awaited<ReturnType<typeof Live2DModel.from>>;

/**
 * Tick rates for the model canvas.
 *
 * The Live2D canvas lives inside the full-desktop overlay window, so every
 * canvas update makes Chromium re-present that whole 2880x1920 alpha-blended
 * surface and DWM blend it again — the per-frame cost is dominated by that
 * present, not by the model's own draw calls. The idle loop (breathing) is slow
 * enough that 10fps still reads as smooth; motions and pointer tracking keep
 * the 30fps budget.
 */
const IDLE_FPS = 10; // breathing loop only
const MOTION_FPS = 20; // a self-triggered gesture is playing
const ACTIVE_FPS = 30; // pointer is on/near the model, or it is being dragged

// Zoom works by resizing the widget box (see widgets/live2dBounds.ts) and
// fitting the model to it, so the model can never grow past the boundary:
// scaling the sprite past its canvas just cropped the character at the edge.

interface AvailableMotion {
  group: string;
  index: number;
  descriptor: string;
  isIdle: boolean;
}

/** Resolves model file path through the asset protocol.
 * Preserving forward slashes ensures pixi-live2d-display correctly resolves relative paths
 * (textures, motions, expressions, moc) to the model's folder rather than the host root.
 */
function resolveModelUrl(model: string): string {
  if (!model) return "";
  if (model.startsWith("http://") || model.startsWith("https://") || model.startsWith("asset://"))
    return model;
  const normalized = model.replace(/\\/g, "/");
  const parts = normalized.split("/").map((part, idx) => {
    if (idx === 0 && /^[a-zA-Z]:$/.test(part)) return part;
    return encodeURIComponent(part);
  });
  return `http://asset.localhost/${parts.join("/")}`;
}

/** Inspect all motion groups and definitions in the model */
function getAvailableMotions(model: L2DModel): AvailableMotion[] {
  const result: AvailableMotion[] = [];
  const definitions = (
    model as unknown as {
      internalModel?: {
        motionManager?: {
          definitions?: Record<string, Array<{ File?: string; file?: string; name?: string }>>;
        };
      };
    }
  ).internalModel?.motionManager?.definitions;

  if (!definitions || typeof definitions !== "object") return result;

  for (const group of Object.keys(definitions)) {
    const list = definitions[group];
    if (!Array.isArray(list)) continue;
    for (let i = 0; i < list.length; i++) {
      const def = list[i];
      if (!def) continue;
      const fileOrName = (def.File || def.file || def.name || "").toLowerCase();
      const groupLower = group.toLowerCase();
      const fullDesc = `${groupLower} ${fileOrName}`;
      const isIdle = groupLower === "idle" || fileOrName.includes("idle");
      result.push({
        group,
        index: i,
        descriptor: fullDesc,
        isIdle,
      });
    }
  }
  return result;
}

const INTERACT_KEYWORDS: Record<"head" | "body" | "special", string[]> = {
  head: ["touch_head", "tap_head", "flick_head", "head", "face", "hair", "ear"],
  body: [
    "touch_body",
    "tap_body",
    "pinch_in",
    "pinch_out",
    "shake",
    "body",
    "chest",
    "belly",
    "bust",
    "main_",
    "tap",
    "touch",
  ],
  special: [
    "touch_special",
    "tap_special",
    "special",
    "wedding",
    "celebrate",
    "login",
    "home",
    "complete",
    "mission",
    "happy",
  ],
};

function selectMotionCandidates(
  motions: AvailableMotion[],
  target: "head" | "body" | "special",
): AvailableMotion[] {
  for (const kw of INTERACT_KEYWORDS[target]) {
    const matched = motions.filter((m) => m.descriptor.includes(kw));
    if (matched.length > 0) return matched;
  }
  const nonIdle = motions.filter((m) => !m.isIdle);
  return nonIdle.length > 0 ? nonIdle : motions;
}

/** Select and play the most fitting motion for the interaction target */
async function playInteractMotion(
  model: L2DModel,
  target: "head" | "body" | "special",
  priority: MotionPriority = MotionPriority.NORMAL,
): Promise<boolean> {
  const motions = getAvailableMotions(model);
  if (motions.length === 0) return false;

  const candidates = selectMotionCandidates(motions, target);
  if (candidates.length === 0) return false;

  const chosen = candidates[Math.floor(Math.random() * candidates.length)];
  invoke("floaty_log", {
    msg: `[live2d] playing motion: group="${chosen.group}" index=${chosen.index} desc="${chosen.descriptor}" prio=${priority}`,
  }).catch(() => undefined);

  try {
    const ok = await model.motion(chosen.group, chosen.index, priority);
    if (!ok && priority === MotionPriority.NORMAL) {
      // Force playback so user interaction is always acknowledged even if another motion is finishing
      return await model.motion(chosen.group, chosen.index, MotionPriority.FORCE);
    }
    return ok;
  } catch {
    return false;
  }
}

export function mountLive2D(root: HTMLElement, id: string): () => void {
  watchPluginEnabled("live2d");
  let cleanup: (() => void) | undefined;
  let disposed = false;
  const wrap = document.createElement("div");
  wrap.className = "live2d-wrap";
  const canvas = document.createElement("canvas");
  wrap.append(canvas);
  const x = document.createElement("button");
  x.type = "button";
  x.className = "icon-btn live2d-x";
  x.title = "Remove";
  x.setAttribute("aria-label", "Remove Live2D widget");
  x.textContent = "×";
  x.addEventListener("pointerdown", (e) => e.stopPropagation());
  wrap.append(x);
  root.append(wrap);

  let dragging = false;
  let pixiApp: PIXI.Application | undefined;
  let currentModel: L2DModel | undefined;
  let trackingTimer: number | undefined;
  let idleTimer: number | undefined;
  let unlistenLive: (() => void) | undefined;
  let onVisibility: (() => void) | undefined;
  let onResize: (() => void) | undefined;
  let offPresence: (() => void) | undefined;
  let modelScale = 1;
  let boxW = BASE_W;
  let boxH = BASE_H;
  let mon: MonitorArea = { x: 0, y: 0, w: window.innerWidth || 1440, h: window.innerHeight || 960 };
  let interactUntil = 0;
  let activeUntil = performance.now() + 3500;
  let motionUntil = 0;

  const wakeFor = (ms: number) => {
    activeUntil = Math.max(activeUntil, performance.now() + ms);
    if (pixiApp && !pixiApp.ticker.started) {
      pixiApp.start();
    }
  };

  const boostActivity = (durationMs = 2000) => {
    wakeFor(durationMs);
    if (pixiApp) pixiApp.ticker.maxFPS = ACTIVE_FPS;
  };

  /** The record the widget is mounted with, kept in sync with the persisted one
   *  so a later save cannot drop the box we just wrote. */
  let liveRec: WidgetRecord | undefined;

  /**
   * This widget's floatie session, or nothing before its record has landed. The
   * gesture below is its own (it clamps the model to its screen rather than
   * handing it between overlays), but where it and the session are the same
   * thing — the position and the box — they go through the session, so the
   * record, the slot and the window can only ever be told once.
   */
  const session = () => (liveRec ? floatie(liveRec) : undefined);

  /**
   * The window's scale factor, cached: a position in window mode is physical px
   * on the way to Tauri, and this widget's drag reads one on every pointermove.
   * `applyZoom` and the mount both refresh it.
   */
  let winScale = 1;

  /** Persist the box (and any position nudge) so the backend agrees with the screen. */
  const saveGeometry = debounce((patch: Record<string, number>) => {
    void (async () => {
      const r = liveRec ?? (await loadRecord(id));
      if (!r) return;
      for (const [k, v] of Object.entries(patch)) {
        if (k === "x" || k === "y") r[k] = Math.round(v);
        else r.data[k] = v;
      }
      liveRec = r;
      await saveRecord(r);
    })();
  }, 400);

  /** Fit the model to the widget box. The box is what the zoom changes. */
  const fitModel = (model: L2DModel): void => {
    model.scale.set(1);
    const mw =
      model.width ||
      (model as unknown as { internalModel?: { width?: number } }).internalModel?.width ||
      300;
    const mh =
      model.height ||
      (model as unknown as { internalModel?: { height?: number } }).internalModel?.height ||
      400;
    const targetW =
      wrap.clientWidth > 0 ? wrap.clientWidth : wrap.offsetWidth > 0 ? wrap.offsetWidth : boxW;
    const targetH =
      wrap.clientHeight > 0 ? wrap.clientHeight : wrap.offsetHeight > 0 ? wrap.offsetHeight : boxH;
    const s = Math.min(targetW / mw, targetH / mh);
    const baseScale = Number.isFinite(s) && s > 0 ? s * 0.98 : 1;
    model.scale.set(baseScale);
    model.anchor.set(0.5, 0.5);
    model.position.set(targetW / 2, targetH / 2);
  };

  /**
   * Zoom to `requested` by resizing the widget box, then keep that box fully
   * inside the desktop. The model is only ever as big as the box, so this is
   * also what stops it expanding over the boundary: past the desktop edge the
   * zoom simply stops growing (and the widget is nudged back into view).
   */
  const applyZoom = async (requested: number, opts?: { persist?: boolean }): Promise<void> => {
    try {
      mon = await monitorArea();
    } catch {
      /* keep the last known area */
    }
    if (disposed) return;
    const prevW = boxW;
    const prevH = boxH;
    const prevScale = modelScale;
    const { scale, w, h } = boxFor(requested, mon);
    boxW = w;
    boxH = h;
    modelScale = scale;
    const factor = await appWin.scaleFactor().catch(() => 1);
    if (disposed) return;
    if (factor > 0) winScale = factor;
    const s = session();
    s?.size(w, h, factor);
    const moved: Record<string, number> = {};
    try {
      if (s) {
        const cur = await s.position();
        if (disposed) return;
        const p = fitInside(cur, { w, h }, mon);
        if (p.x !== cur.x || p.y !== cur.y) {
          // the same scale the old `setLogicalPos` used in window mode
          s.place(p.x, p.y, { scale: factor });
          moved["x"] = p.x;
          moved["y"] = p.y;
        }
      }
    } catch {
      /* keep */
    }
    if (disposed) return;
    // the wrap needs a layout pass before it reports its new size
    requestAnimationFrame(() => {
      if (disposed) return;
      pixiApp?.resize();
      if (currentModel) fitModel(currentModel);
    });
    const changed =
      w !== prevW ||
      h !== prevH ||
      Math.abs(scale - prevScale) > 0.001 ||
      Object.keys(moved).length > 0;
    if (opts?.persist !== false || changed) {
      saveGeometry({ scale, w, h, ...moved });
    }
  };

  /** Focus the model toward a point in logical window pixels (can be negative or outside the window) */
  const focusModel = (model: L2DModel, relX: number, relY: number): void => {
    const internal = (
      model as unknown as {
        internalModel?: {
          focusController?: { focus: (x: number, y: number) => void };
          originalWidth?: number;
          originalHeight?: number;
        };
      }
    ).internalModel;
    if (!internal?.focusController) {
      model.focus(relX, relY);
      return;
    }
    const p = new PIXI.Point(relX, relY);
    model.toModelPosition(p, p, true);
    const w = internal.originalWidth || 300;
    const h = internal.originalHeight || 400;
    const tx = (p.x / w) * 2 - 1;
    const ty = (p.y / h) * 2 - 1;
    const dist = Math.hypot(tx, ty);
    if (dist < 0.001) {
      internal.focusController.focus(0, 0);
    } else {
      const factor = Math.min(1, dist);
      const radian = Math.atan2(ty, tx);
      internal.focusController.focus(Math.cos(radian) * factor, -Math.sin(radian) * factor);
    }
  };

  const resolveTargetRegion = (
    model: L2DModel,
    clientX: number,
    clientY: number,
    overrideTarget?: "head" | "body" | "special",
  ): "head" | "body" | "special" => {
    if (overrideTarget) return overrideTarget;
    let hitAreas: string[] = [];
    try {
      hitAreas = model.hitTest(clientX, clientY) || [];
    } catch {
      /* ignore */
    }

    if (hitAreas.length > 0) {
      const joined = hitAreas.join(" ").toLowerCase();
      if (/head|face|hair|ear|hat|eye|mouth/.test(joined)) return "head";
      if (/special|star|acc/.test(joined)) return "special";
      return "body";
    }

    const bounds = model.getBounds();
    const relY = bounds.height > 0 ? (clientY - bounds.y) / bounds.height : 0.5;
    if (relY < 0.38) return "head";
    if (relY > 0.78) return "special";
    return "body";
  };

  interface InteractOptions {
    overrideTarget?: "head" | "body" | "special";
    priority?: MotionPriority;
  }

  const handleModelInteract = (
    model: L2DModel,
    clientX: number,
    clientY: number,
    opts?: InteractOptions,
  ): void => {
    const priority = opts?.priority ?? MotionPriority.NORMAL;
    boostActivity(5000);
    focusModel(model, clientX, clientY);

    try {
      model.tap(clientX, clientY);
    } catch {
      /* ignore */
    }

    const target = resolveTargetRegion(model, clientX, clientY, opts?.overrideTarget);

    invoke("floaty_log", {
      msg: `[live2d/${id}] interact: target=${target} prio=${priority} pos=(${Math.round(clientX)},${Math.round(clientY)})`,
    }).catch(() => undefined);

    void playInteractMotion(model, target, priority);

    try {
      void model.expression().catch(() => undefined);
    } catch {
      /* ignore */
    }
  };

  let loadGen = 0;

  const showModel = async (url: string): Promise<void> => {
    if (!pixiApp || disposed) return;
    const gen = ++loadGen;
    boostActivity(2500);
    invoke("floaty_log", { msg: `[live2d/${id}] showModel: ${url}` }).catch(() => undefined);
    if (currentModel) {
      try {
        pixiApp.stage.removeChild(currentModel);
        currentModel.destroy();
      } catch {
        /* ignore */
      }
      currentModel = undefined;
    }
    try {
      const model = await Live2DModel.from(url, { autoInteract: false, autoUpdate: false });
      if (disposed || gen !== loadGen || !pixiApp) {
        try {
          model.destroy();
        } catch {
          /* ignore */
        }
        return;
      }
      currentModel = model;
      pixiApp.stage.addChild(model);
      fitModel(model);
      wrap.querySelector(".live2d-failed")?.remove();
      invoke("floaty_log", { msg: `[live2d/${id}] model loaded successfully: ${url}` }).catch(
        () => undefined,
      );
    } catch (err) {
      if (disposed || gen !== loadGen) return;
      invoke("floaty_log", { msg: `[live2d/${id}] model load failed: ${String(err)}` }).catch(
        () => undefined,
      );
      failedBox();
      throw err;
    }
  };

  const failedBox = (): void => {
    if (wrap.querySelector(".live2d-failed")) return;
    const f = document.createElement("div");
    f.className = "live2d-failed";
    f.textContent = "live2d failed to load";
    wrap.append(f);
  };

  void (async () => {
    const rec = await loadRecord(id);
    if (disposed) return;
    if (!rec) {
      wrap.remove();
      return;
    }
    liveRec = rec;
    // zoom + box from the record: scale is the box multiplier, w/h the box itself
    const storedW = typeof rec.data["w"] === "number" ? (rec.data["w"] as number) : 0;
    const storedH = typeof rec.data["h"] === "number" ? (rec.data["h"] as number) : 0;
    if (storedW > 0 && storedH > 0) {
      modelScale = scaleForBox(storedW, storedH);
    } else if (typeof rec.data["scale"] === "number" && (rec.data["scale"] as number) > 0) {
      modelScale = rec.data["scale"] as number;
    }
    boxW = storedW > 0 ? storedW : Math.round(BASE_W * modelScale);
    boxH = storedH > 0 ? storedH : Math.round(BASE_H * modelScale);
    // clamp the box (and the position) to the desktop before the model loads
    void applyZoom(modelScale, { persist: false });
    x.addEventListener("click", (e) => {
      e.stopPropagation();
      if (trackingTimer) window.clearInterval(trackingTimer);
      void removeSelf(rec);
    });
    const onBeforeUnload = () => {
      if (trackingTimer) window.clearInterval(trackingTimer);
    };
    window.addEventListener("beforeunload", onBeforeUnload);
    addPinMenu(wrap, () => liveRec, {
      // the model picker belongs to the widget: switching a model should not
      // need a trip through the settings window
      rows: (api) => addModelMenuRow(api, () => liveRec),
    });
    floatie(rec).watch();

    try {
      await ensureLive2DCore();
      if (disposed) return;
      PIXI.settings.SCALE_MODE = PIXI.SCALE_MODES.LINEAR;
      PIXI.settings.MIPMAP_TEXTURES = PIXI.MIPMAP_MODES.POW2;
      const dpr = Math.min(window.devicePixelRatio || 1, 1.5);
      pixiApp = new PIXI.Application({
        view: canvas,
        backgroundAlpha: 0,
        antialias: false,
        resolution: dpr,
        autoDensity: true,
        resizeTo: wrap,
        powerPreference: "default",
        sharedTicker: false,
        clearBeforeRender: true,
      });
      pixiApp.ticker.maxFPS = IDLE_FPS;

      let tickCount = 0;
      pixiApp.ticker.add(() => {
        if (tickCount++ === 0) {
          invoke("floaty_log", {
            msg: `[live2d] TICKER FIRST TICK, started=${pixiApp?.ticker.started}`,
          }).catch(() => undefined);
        }
        if (currentModel) {
          currentModel.update(pixiApp!.ticker.deltaMS);
        }
        const now = performance.now();
        const targetFps =
          now < activeUntil ? ACTIVE_FPS : now < motionUntil ? MOTION_FPS : IDLE_FPS;
        if (pixiApp!.ticker.maxFPS !== targetFps) {
          pixiApp!.ticker.maxFPS = targetFps;
        }
      });
      let m = typeof rec.data["model"] === "string" ? (rec.data["model"] as string) : "";
      if (!m) {
        try {
          await refreshSettings();
          let root = currentSettings().live2d_root || "";
          if (!root) {
            const s = await invoke<{ live2d_root?: string }>("floaty_get_settings");
            root = s.live2d_root || "";
          }
          if (root) {
            const list = await invoke<Array<{ name: string; path: string }>>("floaty_scan_models", {
              root,
            });
            if (list && list.length > 0) {
              m = list[0].path;
              rec.data["model"] = m;
              void saveRecord(rec);
            }
          }
        } catch {
          /* ignore */
        }
      }
      const modelUrl = resolveModelUrl(m);
      if (modelUrl) {
        await showModel(modelUrl);
      } else {
        failedBox();
      }
      onResize = () => {
        boostActivity(1500);
        void applyZoom(modelScale);
      };
      window.addEventListener("resize", onResize);

      // Follow user mouse movement smoothly across the desktop
      let lastRelX = -99999;
      let lastRelY = -99999;
      let lastFarGlance = 0;

      wrap.addEventListener("pointermove", (e) => {
        if (!currentModel || dragging) return;
        wakeFor(2000);
        const r = wrap.getBoundingClientRect();
        const localX = isOverlayMode() ? e.clientX - r.left : e.clientX;
        const localY = isOverlayMode() ? e.clientY - r.top : e.clientY;
        const hit = currentModel.getBounds().contains(localX, localY);
        wrap.style.cursor = hit ? "pointer" : "grab";
        if (performance.now() < interactUntil) return;
        lastRelX = localX;
        lastRelY = localY;
        focusModel(currentModel, localX, localY);
      });

      const updateCursorTracking = (
        model: L2DModel,
        pos: { x: number; y: number },
        dist: number,
        isNear: boolean,
      ) => {
        if (isNear) {
          if (dist < 3) return;
          lastRelX = pos.x;
          lastRelY = pos.y;
          focusModel(model, pos.x, pos.y);
          wakeFor(1500);
          return;
        }
        const now = performance.now();
        if (dist < 60 || now - lastFarGlance < 2500) return;
        lastFarGlance = now;
        lastRelX = pos.x;
        lastRelY = pos.y;
        focusModel(model, pos.x, pos.y);
        wakeFor(600);
      };

      const pollDesktopCursor = async (): Promise<void> => {
        if (document.hidden || dragging || !currentModel || performance.now() < interactUntil)
          return;
        try {
          const pos = await invoke<{ rel_x: number; rel_y: number } | null>(
            "floaty_window_cursor_pos",
            { label: appWin.label },
          );
          if (!pos || !currentModel || dragging || performance.now() < interactUntil) return;
          const slot = isOverlayMode() ? overlaySlots.get(id) : undefined;
          const localSlot = slot ? toWindow(slot.x, slot.y) : undefined;
          const slotX = localSlot ? localSlot.x : wrap.getBoundingClientRect().left;
          const slotY = localSlot ? localSlot.y : wrap.getBoundingClientRect().top;
          const relX = isOverlayMode() ? pos.rel_x - slotX : pos.rel_x;
          const relY = isOverlayMode() ? pos.rel_y - slotY : pos.rel_y;
          const dist = Math.hypot(relX - lastRelX, relY - lastRelY);

          // Check proximity to Live2D window (300x400)
          const targetW = wrap.clientWidth || 300;
          const targetH = wrap.clientHeight || 400;
          const isNear =
            relX >= -160 && relX <= targetW + 160 && relY >= -160 && relY <= targetH + 160;

          updateCursorTracking(currentModel, { x: relX, y: relY }, dist, isNear);
        } catch {
          /* ignore */
        }
      };
      trackingTimer = window.setInterval(() => {
        void pollDesktopCursor();
      }, 120);

      const syncTickerActivity = () => {
        if (!pixiApp) return;
        if (document.hidden || presenceIsQuiet()) {
          pixiApp.stop();
        } else {
          wakeFor(2000);
        }
      };
      onVisibility = syncTickerActivity;
      document.addEventListener("visibilitychange", onVisibility);
      offPresence = onPresenceChange(syncTickerActivity);
      syncTickerActivity();

      // Periodic natural motion change
      idleTimer = window.setInterval(() => {
        if (!currentModel || performance.now() < interactUntil) return;
        // a gesture needs more than the breathing rate, but far less than pointer
        // tracking: every extra frame here is a full-desktop composite
        motionUntil = performance.now() + 3000;
        wakeFor(500);
        try {
          void currentModel.motion("idle", undefined, MotionPriority.IDLE);
        } catch {
          /* model idles on its own */
        }
      }, 15000);
    } catch (err) {
      invoke("floaty_log", { msg: `[live2d/${id}] init failed: ${String(err)}` }).catch(
        () => undefined,
      );
      failedBox();
    }
    void listen<string>("floaty-live2d-changed", (e) => {
      if (e.payload !== id) return;
      void (async () => {
        const r = await loadRecord(id);
        if (!r) return;
        const m = typeof r.data["model"] === "string" ? (r.data["model"] as string) : "";
        await showModel(resolveModelUrl(m)).catch(() => undefined);
      })();
    })
      .then((unlisten) => {
        if (disposed) unlisten();
        else unlistenLive = unlisten;
      })
      .catch(() => undefined);
    if (!isOverlayMode()) void appWin.show().catch(() => undefined);
    cleanup = () => {
      window.removeEventListener("beforeunload", onBeforeUnload);
      if (onResize) window.removeEventListener("resize", onResize);
      if (onVisibility) document.removeEventListener("visibilitychange", onVisibility);
      offPresence?.();
      if (trackingTimer) window.clearInterval(trackingTimer);
      if (idleTimer) window.clearInterval(idleTimer);
      unlistenLive?.();
      currentModel = undefined;
      pixiApp?.destroy(true);
      pixiApp = undefined;
    };
    if (disposed) cleanup();
  })();

  // Zoom / scale character with mouse wheel and persist to widget record
  wrap.addEventListener(
    "wheel",
    (e) => {
      if (!currentModel) return;
      e.preventDefault();
      boostActivity(1500);
      const zoomIn = e.deltaY < 0;
      const factor = zoomIn ? 1.08 : 0.92;
      // applyZoom clamps to the desktop, so the model stops growing at the edge
      void applyZoom(modelScale * factor);
    },
    { passive: false },
  );

  // Differentiate drag vs click:
  // - Movement > 5px drags the pinned window
  // - Click / tap triggers model motions (head, body, special) and expressions
  // - Rapid double click triggers special force-priority motion
  let lastTapTime = 0;
  let lastTapPos = { x: 0, y: 0 };

  wrap.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || dragging) return;
    const t = e.target as HTMLElement;
    if (t.closest("button")) return;
    e.stopPropagation();

    const isOverlay = isOverlayMode();
    const startScreenX = isOverlay ? e.clientX : e.screenX;
    const startScreenY = isOverlay ? e.clientY : e.screenY;
    const startTime = performance.now();

    let hasDragged = false;
    const s = session();
    const posPromise = s ? s.position().catch(() => ({ x: 0, y: 0 })) : null;

    const onMove = async (ev: PointerEvent) => {
      const curSX = isOverlay ? ev.clientX : ev.screenX;
      const curSY = isOverlay ? ev.clientY : ev.screenY;
      const dist = Math.hypot(curSX - startScreenX, curSY - startScreenY);
      if (!hasDragged && dist > 5) {
        hasDragged = true;
        dragging = true;
        notifyDragging(true);
        try {
          wrap.setPointerCapture(e.pointerId);
        } catch {
          /* ignore */
        }
      }
      if (hasDragged) {
        boostActivity(1000);
        if (!posPromise) return;
        const p = await posPromise;
        // clamp to the desktop: dragging the model off the boundary is exactly
        // what leaves half of it outside the screen
        const dest = fitInside(
          { x: p.x + (curSX - startScreenX), y: p.y + (curSY - startScreenY) },
          { w: boxW, h: boxH },
          mon,
        );
        s?.place(Math.round(dest.x), Math.round(dest.y), { scale: winScale });
      }
    };

    const onUp = (ev: PointerEvent) => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);

      try {
        if (wrap.hasPointerCapture(e.pointerId)) {
          wrap.releasePointerCapture(e.pointerId);
        }
      } catch {
        /* ignore */
      }

      if (hasDragged) {
        // This drag is the widget's own, so it ends the gesture itself: the session's
        // `watch` is what would write the record back in window mode, and it is a
        // no-op in an overlay — so the release saves it, which is the one moment a
        // drag's place is the user's choice rather than a position being tried out.
        void s?.commit();
        window.setTimeout(() => {
          dragging = false;
          notifyDragging(false);
        }, 60);
        return;
      }

      dragging = false;
      notifyDragging(false);
      const elapsed = performance.now() - startTime;
      if (elapsed >= 600 || !currentModel) return;

      const r = wrap.getBoundingClientRect();
      const localX = isOverlay ? ev.clientX - r.left : ev.clientX;
      const localY = isOverlay ? ev.clientY - r.top : ev.clientY;
      interactUntil = performance.now() + 1500;
      const now = performance.now();
      const isDouble =
        now - lastTapTime < 380 && Math.hypot(localX - lastTapPos.x, localY - lastTapPos.y) < 30;
      lastTapTime = now;
      lastTapPos = { x: localX, y: localY };

      if (isDouble) {
        handleModelInteract(currentModel, localX, localY, {
          overrideTarget: "special",
          priority: MotionPriority.FORCE,
        });
      } else {
        handleModelInteract(currentModel, localX, localY);
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  });

  wrap.addEventListener("contextmenu", (e) => e.preventDefault());

  return () => {
    disposed = true;
    cleanup?.();
  };
}

if (import.meta.hot) {
  import.meta.hot.accept(() => {
    window.location.reload();
  });
}
