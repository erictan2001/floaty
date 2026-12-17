import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  addPinMenu,
  appWin,
  applyFloatieAnimation,
  displayName,
  enforceDesktopLayer,
  iconIsMissing,
  isOverlayMode,
  loadRecord,
  monitorArea,
  notifyDragging,
  onSettings,
  removeSelf,
  saveRecord,
  setWidgetSize,
  toRecords,
  watchPluginEnabled,
  watchSettings,
  type WidgetRecord,
} from "./lib";
import { floatie, DRAG_CONTROLS } from "./floatie";
import type { FloatyPlugin, PluginRecord } from "./plugin";
import { BODY, clampTo, GRID } from "./placement";

interface FolderItem {
  name: string;
  target: string;
  icon: string;
  is_dir?: boolean;
}

const CELL = 84;

export function mountFolder(root: HTMLElement, id: string): () => void {
  watchPluginEnabled("folder");
  const wrap = document.createElement("div");
  wrap.className = "folder";
  root.append(wrap);

  let rec: WidgetRecord | undefined;
  let pinArmed = false;
  let items: FolderItem[] = [];
  let expanded = false;
  let suppressClickUntil = 0;
  let itemDragMoved = false;
  let px = 200;
  let py = 200;

  /** The one owner of this folder's place, once the record has loaded. */
  const own = (): ReturnType<typeof floatie> | undefined => (rec ? floatie(rec) : undefined);

  watchSettings();

  const syncAnim = () => {
    // px/py are the folder's place on the desktop, which is its place in the
    // wave (see applyFloatieAnimation).
    applyFloatieAnimation(wrap, id, { x: px, y: py });
  };
  const offSettings = onSettings(syncAnim);
  let unlistenFolder: (() => void) | undefined;
  let cleanup: (() => void) | undefined;
  let disposed = false;

  /**
   * Persist where the folder is. When expanded, persist `collapsedPos` rather than
   * the temporary shifted panel position so unload/hide never relocates the folder icon.
   */
  const persist = () => {
    if (!rec) return;
    const s = floatie(rec);
    const target = expanded && collapsedPos ? collapsedPos : { x: px, y: py };
    s.place(target.x, target.y);
    void s.commit();
  };

  const folderName = (): string =>
    rec && typeof rec.data["name"] === "string" && (rec.data["name"] as string)
      ? (rec.data["name"] as string)
      : "Folder";

  const setWindowSize = async (w: number, h: number): Promise<void> => {
    try {
      const s = await appWin.scaleFactor();
      const k = s > 0 ? s : 1;
      // the open grid's own size, drawn straight: this is scaffolding, not the widget's
      // size, so it must not be written into the record's data (see `pluginSize`)
      setWidgetSize(id, w, h, k);
    } catch {
      /* ignore */
    }
  };

  let collapsedPos: { x: number; y: number } | null = null;

  const expandFolder = async (): Promise<void> => {
    if (expanded) return;
    collapsedPos = { x: px, y: py };

    const cols = Math.min(4, Math.max(1, items.length));
    const rows = Math.max(1, Math.ceil(items.length / cols));
    let targetW = Math.max(cols * CELL + (rows > 4 ? 28 : 20), 220);
    let targetH = Math.min(56 + rows * 82, 420);

    try {
      const mon = await monitorArea();
      // The grid is capped to the screen with the arrangement's own edge clearance, not
      // a `16` typed here: the open panel is a box on the screen like any other, and
      // `clampTo` is what owns the room it keeps from the border.
      targetW = Math.min(targetW, Math.floor(mon.w - GRID.edge * 2));
      targetH = Math.min(targetH, Math.floor(mon.h - GRID.edge * 2));
      // The open grid goes where it has to, clamped like any other box — a second
      // monitor's origin included, which a bare `16` could not have known about.
      const open = clampTo(mon, { x: px, y: py, w: targetW, h: targetH });
      px = open.x;
      py = open.y;
      // drawing only: the open grid's place is scaffolding, not the folder's own place —
      // collapsing restores the place the record kept
      own()?.draw(px, py);
      await setWindowSize(targetW, targetH);
    } catch {
      /* ignore */
    }

    expanded = true;
    wrap.parentElement?.style.setProperty("z-index", "100");
    render();

    // Directories included: excluding them left subfolders blank until the app
    // was restarted, because the startup pass was the only thing resolving them.
    const missingIcons = items.some((it) => iconIsMissing(it.icon));
    if (missingIcons) {
      invoke("floaty_resolve_folder_icons", { folderId: id }).catch(() => undefined);
    }
  };

  const collapseFolder = async (): Promise<void> => {
    if (!expanded) return;
    expanded = false;
    wrap.parentElement?.style.removeProperty("z-index");

    if (collapsedPos) {
      px = collapsedPos.x;
      py = collapsedPos.y;
      collapsedPos = null;
    }

    try {
      const mon = await monitorArea();
      // Collapsing back leaves the tile on the screen, and it keeps the grid's edge
      // clearance rather than going flush — which is the one place this file and
      // `appicon.ts` deliberately disagree about a clamp. Same rule, own margin.
      const closed = clampTo(mon, { x: px, y: py, w: BODY.w, h: BODY.h }, GRID.edge);
      px = closed.x;
      py = closed.y;

      persist();
      await setWindowSize(BODY.w, BODY.h);
    } catch {
      /* ignore */
    }

    render();
  };

  /** What an item shows when it has no icon, or the one it has will not load. */
  const fallbackVisual = (it: FolderItem, mini: boolean): HTMLElement => {
    if (it.is_dir) {
      const glyph = document.createElement("div");
      glyph.className = mini ? "ffolder fmini-dir" : "ffolder";
      if (!mini) glyph.style.transform = "scale(0.85)";
      return glyph;
    }
    const ch = document.createElement("span");
    ch.className = mini ? "fmini-letter" : "fletter";
    ch.textContent = (it.name.trim()[0] ?? "?").toUpperCase();
    return ch;
  };

  const createItemVisual = (it: FolderItem, mini: boolean): HTMLElement => {
    if (it.icon) {
      const img = document.createElement("img");
      img.src = it.icon;
      img.alt = "";
      img.draggable = false;
      // An icon is a file; if it is gone the item keeps its place with the
      // letter (or the folder glyph) rather than an image that never loads.
      // `floaty_resolve_folder_icons` re-resolves it on the folder's next open.
      img.onerror = () => img.replaceWith(fallbackVisual(it, mini));
      return img;
    }
    return fallbackVisual(it, mini);
  };

  const createGhostElement = (it: FolderItem, clientX: number, clientY: number): HTMLElement => {
    const ghost = document.createElement("div");
    ghost.className = "floaty-drag-ghost";
    ghost.style.transform = `translate3d(${clientX - 36}px, ${clientY - 36}px, 0)`;
    if (it.icon && it.icon !== "none") {
      const gImg = document.createElement("img");
      gImg.src = it.icon;
      ghost.append(gImg);
    } else if (it.is_dir) {
      const gGlyph = document.createElement("div");
      gGlyph.className = "ffolder ghost-folder";
      ghost.append(gGlyph);
    } else {
      const gTile = document.createElement("div");
      gTile.className = "ghost-letter";
      gTile.textContent = (it.name.trim()[0] ?? "?").toUpperCase();
      ghost.append(gTile);
    }
    const gLab = document.createElement("span");
    gLab.className = "ghost-label";
    gLab.textContent = it.name;
    ghost.append(gLab);
    return ghost;
  };

  const renderCollapsed = () => {
    const tile = document.createElement("div");
    tile.className = "ftile";
    const shown = items.slice(0, 4);
    if (shown.length === 0) {
      const glyph = document.createElement("div");
      glyph.className = "ffolder";
      tile.append(glyph);
    } else {
      const minis = document.createElement("div");
      minis.className = "fminis";
      for (const it of shown) {
        minis.append(createItemVisual(it, true));
      }
      tile.append(minis);
    }
    if (items.length > 0) {
      const badge = document.createElement("div");
      badge.className = "fbadge";
      badge.textContent = String(items.length);
      tile.append(badge);
    }
    const x = document.createElement("button");
    x.type = "button";
    x.className = "launcher-x";
    x.title = "Remove";
    x.setAttribute("aria-label", "Remove folder");
    x.textContent = "×";
    x.addEventListener("pointerdown", (e) => e.stopPropagation());
    x.addEventListener("click", (e) => {
      e.stopPropagation();
      if (rec) void removeSelf(rec);
    });
    const nm = document.createElement("div");
    nm.className = "launcher-name";
    nm.textContent = folderName();
    nm.title = folderName();
    wrap.append(tile, x, nm);
    void setWindowSize(BODY.w, BODY.h);
  };

  const setupItemDrag = (b: HTMLButtonElement, it: FolderItem) => {
    b.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      e.stopPropagation();
      itemDragMoved = false;
      const isOverlay = isOverlayMode();
      const sx = isOverlay ? e.clientX : e.screenX;
      const sy = isOverlay ? e.clientY : e.screenY;
      let out = false;
      let captured = false;
      let ghost: HTMLElement | null = null;

      const onMove = (ev: PointerEvent) => {
        const curSX = isOverlay ? ev.clientX : ev.screenX;
        const curSY = isOverlay ? ev.clientY : ev.screenY;
        if (!out && Math.hypot(curSX - sx, curSY - sy) > 8) {
          out = true;
          itemDragMoved = true;
          b.classList.add("dragging-out");
          suppressClickUntil = performance.now() + 300;
          notifyDragging(true);
          if (!captured) {
            captured = true;
            try {
              b.setPointerCapture(e.pointerId);
            } catch {
              /* ignore */
            }
          }
          ghost = createGhostElement(it, ev.clientX, ev.clientY);
          document.body.append(ghost);
        }
        if (ghost) {
          ghost.style.transform = `translate3d(${ev.clientX - 36}px, ${ev.clientY - 36}px, 0)`;
        }
      };

      let cancelHandler: (() => void) | undefined;

      const onUp = (ev: PointerEvent) => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        window.removeEventListener("pointercancel", onUp);
        if (cancelHandler) {
          window.removeEventListener("floaty-cancel-drag", cancelHandler);
          cancelHandler = undefined;
        }
        if (captured) {
          try {
            if (b.hasPointerCapture(e.pointerId)) b.releasePointerCapture(e.pointerId);
          } catch {
            /* ignore */
          }
        }
        if (ghost) {
          ghost.remove();
          ghost = null;
        }
        b.classList.remove("dragging-out");
        if (out) notifyDragging(false);
        if (!out) return;

        const isInside = isOverlay
          ? (() => {
              const r = wrap.getBoundingClientRect();
              return (
                ev.clientX >= r.left + 4 &&
                ev.clientX <= r.right - 4 &&
                ev.clientY >= r.top + 4 &&
                ev.clientY <= r.bottom - 4
              );
            })()
          : ev.clientX >= 0 &&
            ev.clientY >= 0 &&
            ev.clientX < window.innerWidth &&
            ev.clientY < window.innerHeight;

        if (isInside) return;

        let nx = isOverlay ? Math.round(ev.clientX - 46) : Math.round(px + ev.clientX - 46);
        let ny = isOverlay ? Math.round(ev.clientY - 56) : Math.round(py + ev.clientY - 56);
        if (isOverlay) {
          const monW = window.innerWidth || 1920;
          const monH = window.innerHeight || 1080;
          // The dragged-out item lands in *this window's* space, so the arrangement's
          // screen rectangle is not what it is clamped against: this overlay covers one
          // screen and its own (0, 0) is that screen's corner. The rule is still
          // `clampTo`'s, with the tile's clearance rather than the flush one a dragged
          // icon gets — an item being dragged out is not being nudged to the edge.
          const at = clampTo(
            { x: 0, y: 0, w: monW, h: monH },
            { x: nx, y: ny, w: BODY.w, h: BODY.h },
            GRID.edge,
          );
          nx = at.x;
          ny = at.y;
        }
        const index = items.findIndex((x) => x.target === it.target);
        if (index >= 0) {
          const at = toRecords(nx, ny);
          invoke("floaty_ungroup", { folderId: id, index, x: at.x, y: at.y })
            .then(() => reload())
            .catch(() => undefined);
        }
      };

      cancelHandler = () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        window.removeEventListener("pointercancel", onUp);
        window.removeEventListener("floaty-cancel-drag", cancelHandler!);
        cancelHandler = undefined;
        if (captured) {
          try {
            if (b.hasPointerCapture(e.pointerId)) b.releasePointerCapture(e.pointerId);
          } catch {
            /* ignore */
          }
        }
        if (ghost) {
          ghost.remove();
          ghost = null;
        }
        b.classList.remove("dragging-out");
        if (out) notifyDragging(false);
        out = false;
        itemDragMoved = false;
      };
      window.addEventListener("floaty-cancel-drag", cancelHandler);
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
      window.addEventListener("pointercancel", onUp);
    });
  };

  const renderExpanded = () => {
    const head = document.createElement("div");
    head.className = "fhead";
    const dot = document.createElement("span");
    dot.className = "fhead-dot";
    const nm = document.createElement("span");
    nm.className = "fhead-name";
    nm.textContent = folderName();
    nm.title = "Click to rename";
    nm.style.cursor = "text";
    nm.addEventListener("click", (e) => {
      e.stopPropagation();
      const input = document.createElement("input");
      input.className = "fname-edit";
      input.value = folderName();
      input.maxLength = 24;
      let settled = false;
      const commit = (save: boolean) => {
        if (settled) return;
        settled = true;
        if (save && rec) {
          const newName = input.value.trim() || "Folder";
          const onDisk = typeof rec.data["path"] === "string" && rec.data["path"];
          if (onDisk) {
            // One writer: for a folder that is a real directory the disk rename *is* the
            // rename — it writes the new name into the record and announces it, and a
            // refusal (a name that is taken, one Windows will not accept) leaves the tile
            // saying what the folder is really called instead of saving a name it never got.
            void invoke("floaty_rename_folder_dir", { folderId: id, newName }).catch(
              (err: unknown) => {
                void invoke("floaty_log", { msg: `[folder] rename refused: ${String(err)}` }).catch(
                  () => undefined,
                );
              },
            );
          } else {
            // A folder made only of items exists in its record; there is nowhere else its
            // name could live.
            rec.data["name"] = newName;
            void saveRecord(rec).catch(() => undefined);
          }
        }
        render();
      };
      input.addEventListener("keydown", (ev) => {
        if (ev.key === "Enter") commit(true);
        else if (ev.key === "Escape") commit(false);
      });
      input.addEventListener("blur", () => commit(true));
      input.addEventListener("pointerdown", (ev) => ev.stopPropagation());
      input.addEventListener("click", (ev) => ev.stopPropagation());
      head.replaceChild(input, nm);
      input.focus();
      input.select();
    });
    const shut = document.createElement("button");
    shut.type = "button";
    shut.className = "fshut";
    shut.title = "Collapse";
    shut.setAttribute("aria-label", "Collapse folder");
    shut.textContent = "–";
    shut.addEventListener("pointerdown", (e) => e.stopPropagation());
    shut.addEventListener("click", (e) => {
      e.stopPropagation();
      void collapseFolder();
    });
    head.append(dot, nm, shut);
    const grid = document.createElement("div");
    grid.className = "fgrid";
    const cols = Math.min(4, Math.max(1, items.length));
    grid.style.gridTemplateColumns = `repeat(${cols}, 1fr)`;
    if (items.length === 0) {
      const empty = document.createElement("div");
      empty.className = "fempty";
      empty.textContent = "drag app icons or files onto this folder";
      grid.append(empty);
    }
    for (const it of items) {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "fitem";
      b.title = it.name;
      b.append(createItemVisual(it, false));
      const lab = document.createElement("span");
      lab.className = "flabel";
      lab.textContent = displayName(it.name);
      b.append(lab);
      setupItemDrag(b, it);
      b.addEventListener("click", (e) => {
        e.stopPropagation();
        if (itemDragMoved) {
          itemDragMoved = false;
          return;
        }
        b.classList.add("go");
        window.setTimeout(() => b.classList.remove("go"), 500);
        invoke("floaty_launch_target", { target: it.target }).catch(() => {
          b.classList.remove("go");
          b.classList.add("shake");
          window.setTimeout(() => b.classList.remove("shake"), 500);
        });
      });
      grid.append(b);
    }
    wrap.append(head, grid);
    const rows = Math.max(1, Math.ceil(items.length / cols));
    const targetW = Math.max(cols * CELL + (rows > 4 ? 28 : 20), 220);
    const targetH = Math.min(56 + rows * 82, 420);
    void setWindowSize(targetW, targetH);
  };

  const render = () => {
    wrap.innerHTML = "";
    wrap.classList.toggle("open", expanded);
    if (!expanded) {
      renderCollapsed();
    } else {
      renderExpanded();
    }
  };

  const reload = async (): Promise<void> => {
    const r = await loadRecord(id);
    if (disposed) return;
    if (!r) {
      wrap.remove();
      return;
    }
    rec = r;
    if (!pinArmed) {
      pinArmed = true;
      addPinMenu(wrap, () => rec);
    }
    const raw = r.data["items"];
    items = Array.isArray(raw)
      ? (raw as FolderItem[]).filter((it) => it && typeof it.target === "string")
      : [];
    try {
      const p = await floatie(r).position();
      if (disposed) return;
      px = p.x;
      py = p.y;
    } catch {
      px = r.x;
      py = r.y;
    }
    syncAnim();
    render();
  };

  void (async () => {
    await reload();
    if (disposed) return;
    // belt and braces with the builder flag: folders live under real apps
    enforceDesktopLayer();
    const r = rec;
    if (r) {
      // The drag is the session's: one gesture for every kind, with what this folder does
      // around it said as hooks. In open mode the grid and its controls keep their own
      // presses — `controls` is what says so.
      const session = floatie(r);
      session.attachDrag(wrap, {
        windowDrag: "manual",
        controls: `${DRAG_CONTROLS}, .fgrid`,
        onPress: () => {
          // same held state the app tile uses: it is what lets the merge preview
          // shrink the dragged folder as it hovers another tile
          wrap.classList.add("held");
        },
        onPlace: (x, y) => {
          px = x;
          py = y;
        },
        onRelease: async (_ev, moved) => {
          wrap.classList.remove("held");
          if (!moved) return false;
          // Group mode: the backend merges this folder into whatever it landed on, and
          // answers with an id when it did — the slot is unmounted and there is nothing
          // left to persist.
          const merged = await invoke<string | null>("floaty_dropped", {
            id,
            x: session.rec.x,
            y: session.rec.y,
          }).catch(() => null);
          if (merged) return true;
          // the open grid folds back to where the folder was dropped
          if (expanded) collapsedPos = { x: px, y: py };
          return false;
        },
      });
    }
    const onBeforeUnload = () => persist();
    const onVisibility = () => {
      if (document.hidden) persist();
    };
    window.addEventListener("beforeunload", onBeforeUnload);
    document.addEventListener("visibilitychange", onVisibility);
    void listen<string>("floaty-folder-changed", (e) => {
      if (e.payload === id) void reload();
    })
      .then((unlisten) => {
        if (disposed) unlisten();
        else unlistenFolder = unlisten;
      })
      .catch(() => undefined);
    if (!isOverlayMode()) void appWin.show().catch(() => undefined);
    cleanup = () => {
      window.removeEventListener("beforeunload", onBeforeUnload);
      document.removeEventListener("visibilitychange", onVisibility);
      unlistenFolder?.();
    };
    if (disposed) cleanup();
  })();

  wrap.addEventListener("click", (e) => {
    e.stopPropagation();
    if (own()?.dragging || performance.now() < suppressClickUntil) return;
    // collapse only via the – button, so clicks inside the open panel
    // (rename field included) never fold it away by accident
    if (expanded) return;
    void expandFolder();
  });
  wrap.addEventListener("contextmenu", (e) => e.preventDefault());

  return () => {
    disposed = true;
    offSettings();
    cleanup?.();
  };
}

export const folderPlugin: FloatyPlugin = {
  kind: "folder",
  mount: mountFolder,
  describe: (rec: PluginRecord) => {
    const raw = rec.data["items"];
    const n = Array.isArray(raw) ? raw.length : 0;
    const nm =
      typeof rec.data["name"] === "string" && rec.data["name"] ? rec.data["name"] : "folder";
    const path = typeof rec.data["path"] === "string" ? rec.data["path"] : "";
    return path
      ? `${nm} (${n} item${n === 1 ? "" : "s"}) — ${path}`
      : `${nm} (${n} item${n === 1 ? "" : "s"})`;
  },
};
