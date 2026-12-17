import {
  addPinMenu,
  appWin,
  debounce,
  loadRecord,
  makeBar,
  removeSelf,
  saveRecord,
  watchPluginEnabled,
} from "./lib";
import { floatie } from "./floatie";
import type { FloatyPlugin, PluginRecord } from "./plugin";

export function mountNote(root: HTMLElement, id: string): () => void {
  watchPluginEnabled("note");
  let disposed = false;
  let flushSave: (() => void) | undefined;
  let onBeforeUnload: (() => void) | undefined;

  const wrap = document.createElement("div");
  wrap.className = "bubble note";
  const area = document.createElement("textarea");
  area.className = "note-area";
  area.placeholder = "let it float...";
  area.setAttribute("aria-label", "Sticky note");
  wrap.append(area);
  root.append(wrap);

  void (async () => {
    const rec = await loadRecord(id);
    if (!rec || disposed) return;
    wrap.prepend(makeBar("note", () => void removeSelf(rec)));
    // the bar is not a handle of its own any more: a press anywhere on the panel
    // drags, and the textarea below keeps its own behaviour
    floatie(rec).attachDrag(wrap);
    addPinMenu(wrap, () => rec);
    // restore saved size
    const w = typeof rec.data["w"] === "number" ? (rec.data["w"] as number) : 0;
    const h = typeof rec.data["h"] === "number" ? (rec.data["h"] as number) : 0;
    if (w > 100 && h > 100) {
      try {
        const s = await appWin.scaleFactor();
        const k = s > 0 ? s : 1;
        floatie(rec).size(Math.min(w, 1400), Math.min(h, 1400), k);
      } catch {
        /* keep default size */
      }
    }
    if (disposed) return;
    floatie(rec).resizeHandle(wrap);
    area.value = typeof rec.data["text"] === "string" ? (rec.data["text"] as string) : "";
    let dirty = false;
    const commitNow = () => {
      if (!dirty) return;
      dirty = false;
      rec.data["text"] = area.value;
      void saveRecord(rec);
    };
    const persist = debounce(commitNow, 400);
    area.addEventListener("input", () => {
      dirty = true;
      persist();
    });
    area.addEventListener("blur", commitNow);
    flushSave = commitNow;
    onBeforeUnload = commitNow;
    window.addEventListener("beforeunload", onBeforeUnload);
    floatie(rec).watch();
  })();

  return () => {
    disposed = true;
    flushSave?.();
    if (onBeforeUnload) window.removeEventListener("beforeunload", onBeforeUnload);
  };
}

export const notePlugin: FloatyPlugin = {
  kind: "note",
  mount: mountNote,
  describe: (rec: PluginRecord) => {
    const t = rec.data["text"];
    return typeof t === "string" && t ? t.slice(0, 32) : undefined;
  },
};
