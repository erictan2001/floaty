import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  addPinMenu,
  appWin,
  loadRecord,
  makeBar,
  removeSelf,
  saveRecord,
  watchPluginEnabled,
  type WidgetRecord,
} from "./lib";
import { floatie } from "./floatie";
import type { FloatyPlugin } from "./plugin";

const DEFAULT_FOCUS_S = 25 * 60;
const DEFAULT_BREAK_S = 5 * 60;

/**
 * The authoritative focus session, as Rust exposes it. Every clock on every
 * overlay renders this same state; no clock owns a timer of its own.
 */
interface FocusView {
  phase: "idle" | "focus" | "break";
  running: boolean;
  remaining_secs: number;
  focus_secs: number;
  break_secs: number;
  rounds: number;
}

const IDLE_VIEW: FocusView = {
  phase: "idle",
  running: false,
  remaining_secs: 0,
  focus_secs: 0,
  break_secs: 0,
  rounds: 0,
};

function fmt(total: number): string {
  const m = Math.floor(total / 60)
    .toString()
    .padStart(2, "0");
  const s = (total % 60).toString().padStart(2, "0");
  return `${m}:${s}`;
}

export function mountClock(root: HTMLElement, id: string): () => void {
  watchPluginEnabled("clock");
  const wrap = document.createElement("div");
  wrap.className = "bubble clock";

  const time = document.createElement("div");
  time.className = "clock-time";
  const date = document.createElement("div");
  date.className = "clock-date";

  const pomo = document.createElement("div");
  pomo.className = "pomo";
  const mode = document.createElement("div");
  mode.className = "pomo-mode";
  const ring = document.createElement("div");
  ring.className = "pomo-ring";
  const pomoTime = document.createElement("div");
  pomoTime.className = "pomo-time";
  ring.append(pomoTime);
  const row = document.createElement("div");
  row.className = "pomo-row";
  const startBtn = document.createElement("button");
  startBtn.type = "button";
  startBtn.className = "pill";
  startBtn.textContent = "start";
  const resetBtn = document.createElement("button");
  resetBtn.type = "button";
  resetBtn.className = "pill ghost";
  resetBtn.textContent = "reset";
  for (const b of [startBtn, resetBtn]) {
    b.addEventListener("pointerdown", (e) => e.stopPropagation());
  }
  row.append(startBtn, resetBtn);
  const cycles = document.createElement("div");
  cycles.className = "pomo-cycles";
  pomo.append(mode, ring, row, cycles);
  wrap.append(time, date, pomo);
  root.append(wrap);

  // scale content to fit the slot/container rather than the full overlay viewport
  const fitClock = () => {
    const w = root.clientWidth || wrap.parentElement?.clientWidth || window.innerWidth;
    const h = root.clientHeight || wrap.parentElement?.clientHeight || window.innerHeight;
    const z = Math.min(1, w / 250, h / 330);
    wrap.style.setProperty("zoom", z > 0 ? String(z) : "1");
  };
  const ro =
    typeof ResizeObserver === "function" ? new ResizeObserver(() => fitClock()) : undefined;
  ro?.observe(root);
  window.addEventListener("resize", fitClock);
  fitClock();

  const tickClock = () => {
    const now = new Date();
    time.textContent = now.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    date.textContent = now.toLocaleDateString([], {
      weekday: "short",
      month: "short",
      day: "numeric",
    });
  };
  tickClock();
  const clockTimer = window.setInterval(tickClock, 5000);

  // This clock's saved durations are preferences: they are the defaults its own
  // Start button uses when no session is running. They never drive the timer.
  let focusS = DEFAULT_FOCUS_S;
  let breakS = DEFAULT_BREAK_S;
  let recRef: WidgetRecord | undefined;
  let view: FocusView = IDLE_VIEW;
  let fetchedAt = Date.now();

  const activePhase = (): "focus" | "break" => (view.phase === "break" ? "break" : "focus");

  // A display-only countdown derived from the last authoritative view. The
  // backend owns the deadline; reaching zero asks it what phase comes next.
  const leftSecs = () => {
    if (view.phase === "idle") return focusS;
    if (!view.running) return Math.max(0, view.remaining_secs);
    const elapsed = Math.floor((Date.now() - fetchedAt) / 1000);
    return Math.max(0, view.remaining_secs - elapsed);
  };

  const render = () => {
    const phase = activePhase();
    const left = leftSecs();
    mode.textContent = phase;
    wrap.dataset.phase = phase;
    pomoTime.textContent = fmt(left);
    const total =
      view.phase === "idle"
        ? phase === "focus"
          ? focusS
          : breakS
        : (phase === "focus" ? view.focus_secs : view.break_secs) ||
          (phase === "focus" ? focusS : breakS);
    const pct = total > 0 ? 100 - Math.round((left / total) * 100) : 0;
    ring.style.setProperty("--pct", `${Math.min(100, Math.max(0, pct))}%`);
    startBtn.textContent = view.running ? "pause" : view.phase === "idle" ? "start" : "resume";
    cycles.textContent =
      view.rounds === 0
        ? "no rounds yet"
        : `${view.rounds} round${view.rounds === 1 ? "" : "s"} done`;
  };

  const applyView = (next: FocusView) => {
    view = next;
    fetchedAt = Date.now();
    render();
  };

  const refresh = async () => {
    try {
      applyView(await invoke<FocusView>("floaty_focus_state"));
    } catch {
      /* keep the last authoritative state on screen */
    }
  };

  const toggle = async () => {
    try {
      applyView(
        await invoke<FocusView>("floaty_focus_toggle", {
          focusSecs: Math.min(10800, Math.max(60, Math.round(focusS))),
          breakSecs: Math.min(3600, Math.max(0, Math.round(breakS))),
        }),
      );
    } catch (err) {
      void invoke("floaty_log", { msg: `[clock] focus toggle failed: ${String(err)}` }).catch(
        () => undefined,
      );
      await refresh();
    }
  };

  const stopSession = async () => {
    try {
      applyView(await invoke<FocusView>("floaty_focus_stop"));
    } catch (err) {
      void invoke("floaty_log", { msg: `[clock] focus stop failed: ${String(err)}` }).catch(
        () => undefined,
      );
      await refresh();
    }
  };

  startBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    void toggle();
  });
  resetBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    void stopSession();
  });
  render();

  // tap the timer to edit focus/break lengths (minutes); persisted per widget
  const editRow = document.createElement("div");
  editRow.className = "pomo-edit";
  editRow.style.display = "none";
  const focusInput = document.createElement("input");
  focusInput.className = "pomo-num";
  focusInput.type = "number";
  focusInput.min = "1";
  focusInput.max = "180";
  focusInput.title = "Focus minutes";
  focusInput.setAttribute("aria-label", "Focus minutes");
  const breakInput = document.createElement("input");
  breakInput.className = "pomo-num";
  breakInput.type = "number";
  breakInput.min = "1";
  breakInput.max = "60";
  breakInput.title = "Break minutes";
  breakInput.setAttribute("aria-label", "Break minutes");
  const saveEdit = document.createElement("button");
  saveEdit.type = "button";
  saveEdit.className = "pill small";
  saveEdit.textContent = "set";
  editRow.append(focusInput, breakInput, saveEdit);
  pomo.insertBefore(editRow, cycles);
  const openEdit = () => {
    if (view.running) return;
    focusInput.value = String(Math.round(focusS / 60));
    breakInput.value = String(Math.round(breakS / 60));
    row.style.display = "none";
    editRow.style.display = "flex";
    focusInput.focus();
    focusInput.select();
  };
  const closeEdit = (save: boolean) => {
    if (save) {
      const fm = Math.min(180, Math.max(1, Math.round(Number(focusInput.value) || 0)));
      const bm = Math.min(60, Math.max(1, Math.round(Number(breakInput.value) || 0)));
      if (fm > 0) focusS = fm * 60;
      if (bm > 0) breakS = bm * 60;
      // Preferences only: an active session keeps its own lengths.
      if (recRef) {
        recRef.data["focus_s"] = focusS;
        recRef.data["break_s"] = breakS;
        void saveRecord(recRef);
      }
    }
    editRow.style.display = "none";
    row.style.display = "flex";
    render();
  };
  pomoTime.style.cursor = "pointer";
  pomoTime.title = "Click to edit timer lengths";
  pomoTime.addEventListener("click", (e) => {
    e.stopPropagation();
    openEdit();
  });
  saveEdit.addEventListener("click", (e) => {
    e.stopPropagation();
    closeEdit(true);
  });
  for (const inp of [focusInput, breakInput]) {
    inp.addEventListener("pointerdown", (e) => e.stopPropagation());
    inp.addEventListener("keydown", (e) => {
      if (e.key === "Enter") closeEdit(true);
      else if (e.key === "Escape") closeEdit(false);
    });
  }

  let disposed = false;

  void (async () => {
    const rec = await loadRecord(id);
    if (!rec || disposed) return;
    wrap.prepend(makeBar("clock", () => void removeSelf(rec)));
    // the bar is not a handle of its own any more: a press anywhere on the panel
    // drags, and the buttons and inputs below keep their own behaviour
    floatie(rec).attachDrag(wrap);
    addPinMenu(wrap, () => rec);
    recRef = rec;
    // saved lengths: this clock's own defaults for a new session
    const fs =
      typeof rec.data["focus_s"] === "number"
        ? Math.min(10800, Math.max(60, Math.round(rec.data["focus_s"] as number)))
        : 0;
    const bs =
      typeof rec.data["break_s"] === "number"
        ? Math.min(3600, Math.max(60, Math.round(rec.data["break_s"] as number)))
        : 0;
    if (fs > 0) focusS = fs;
    if (bs > 0) breakS = bs;
    await refresh();
    if (disposed) return;
    render();
    // restore saved size
    const w = typeof rec.data["w"] === "number" ? (rec.data["w"] as number) : 0;
    const h = typeof rec.data["h"] === "number" ? (rec.data["h"] as number) : 0;
    if (w > 100 && h > 100) {
      try {
        const s = await appWin.scaleFactor();
        if (disposed) return;
        const k = s > 0 ? s : 1;
        floatie(rec).size(Math.min(w, 1400), Math.min(h, 1400), k);
      } catch {
        /* keep default size */
      }
    }
    if (disposed) return;
    floatie(rec).resizeHandle(wrap);
    floatie(rec).watch();
  })();

  // One listener per clock, and every timer it started, disposed on unmount.
  let stopFocusListen: (() => void) | undefined;
  void listen<FocusView>("floaty-focus-changed", (event) => {
    applyView(event.payload);
  })
    .then((unlisten) => {
      if (disposed) unlisten();
      else stopFocusListen = unlisten;
    })
    .catch(() => undefined);
  const pomoTimer = window.setInterval(() => {
    if (view.phase === "idle") return;
    render();
    if (view.running && leftSecs() <= 0) void refresh();
  }, 1000);
  void refresh();

  return () => {
    disposed = true;
    ro?.disconnect();
    window.clearInterval(clockTimer);
    window.clearInterval(pomoTimer);
    window.removeEventListener("resize", fitClock);
    stopFocusListen?.();
  };
}

export const clockPlugin: FloatyPlugin = {
  kind: "clock",
  mount: mountClock,
  describe: () => undefined,
};
