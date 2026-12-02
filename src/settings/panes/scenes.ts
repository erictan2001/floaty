/**
 * Desktop scenes: named snapshots of floatie presentation (positions, sizes,
 * layers, and pinning flags).
 *
 * Panes read cached store data rather than independently fetching on each
 * redraw. CRUD mutations notify through store changes, keeping the settings
 * window in sync.
 */

import { invoke } from "@tauri-apps/api/core";
import { safe } from "../api";
import { card, el, emptyState, group } from "../dom";
import type { Pane } from "../pane";
import {
  reloadScenes,
  sceneError,
  scenes,
  scenesLoaded,
  type SceneApplyReport,
  type SceneSummary,
} from "../store";

let host: HTMLElement | undefined;
let statusEl: HTMLElement | undefined;
let message = "";
let isSaving = false;
let editingSceneId: string | null = null;
let confirmingUpdateId: string | null = null;
let confirmingDeleteId: string | null = null;
let inFlightActionId: string | null = null;
let savedDraftName = "";

function say(text: string): void {
  message = text;
  if (statusEl?.isConnected) statusEl.textContent = text;
}

function formatTimestamp(unixSecs: number): string {
  if (!unixSecs) return "";
  const d = new Date(unixSecs * 1000);
  return d.toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function draw(force = false): void {
  if (!host || !host.isConnected) return;
  // Do not rebuild a focused input under the user's cursor during a background refresh.
  if (!force) {
    const activeEl = document.activeElement;
    if (activeEl instanceof HTMLElement && host.contains(activeEl) && activeEl.matches("input")) {
      return;
    }
  }
  host.innerHTML = "";
  host.append(saveGroup(), statusLine(), listGroup());
}

function statusLine(): HTMLElement {
  statusEl = el("p", "set-sub set-status", message);
  return statusEl;
}

/** Explanatory group and save form to capture current desktop layout. */
function saveGroup(): HTMLElement {
  const isBusy = inFlightActionId !== null || isSaving;
  const group_ = group(
    "Save layout",
    "A scene is a snapshot of where floaties are right now — their position, size, layer, and pinning. Saving remembers this layout without touching your notes or files.",
  );
  const row = el("div", "set-actions");
  const input = el("input", "search");
  input.type = "text";
  input.placeholder = "Scene name (e.g. Work, Focus, Tidy)…";
  input.value = savedDraftName;
  input.setAttribute("aria-label", "Scene name");
  input.maxLength = 80;
  input.disabled = isBusy;

  input.addEventListener("input", () => {
    savedDraftName = input.value;
  });

  const saveBtn = el("button", "pill", isSaving ? "saving…" : "save current layout");
  saveBtn.type = "button";
  saveBtn.disabled = isBusy;

  const performSave = async (): Promise<void> => {
    const name = input.value.trim();
    if (!name) {
      say("enter a scene name first");
      input.focus();
      return;
    }
    if (isSaving || inFlightActionId !== null) return;
    isSaving = true;
    draw(true);
    try {
      const summary = await safe("save scene", () =>
        invoke<SceneSummary>("floaty_scene_save", { name }),
      );
      if (summary) {
        savedDraftName = "";
        say(
          `saved scene '${summary.name}' with ${summary.count} floatie${summary.count === 1 ? "" : "s"}`,
        );
        await reloadScenes();
      }
    } finally {
      isSaving = false;
      draw(true);
    }
  };

  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      void performSave();
    } else if (e.key === "Escape") {
      input.value = "";
      savedDraftName = "";
      input.blur();
    }
  });

  saveBtn.addEventListener("click", () => {
    void performSave();
  });

  row.append(input, saveBtn);
  group_.body.append(row);
  return group_.root;
}

function listGroup(): HTMLElement {
  const all = scenes();
  const title = all.length > 0 ? `Saved scenes (${all.length})` : "Saved scenes";
  const group_ = group(
    title,
    "Switch layouts or overwrite them as your desk evolves. Applying a scene moves matching floaties and skips any that were deleted.",
  );

  if (!scenesLoaded()) {
    group_.body.append(emptyState("loading scenes…"));
    return group_.root;
  }

  const err = sceneError();
  if (err) {
    group_.body.append(emptyState("could not load scenes — check floaty.log"));
    return group_.root;
  }

  if (all.length === 0) {
    group_.body.append(
      emptyState("no scenes saved yet — arrange your desktop and save a layout above"),
    );
    return group_.root;
  }

  for (const scene of all) {
    group_.body.append(sceneCard(scene));
  }

  return group_.root;
}

function sceneCard(scene: SceneSummary): HTMLElement {
  const item = card(true);
  const isBusy = inFlightActionId !== null || isSaving;
  const isEditingThis = editingSceneId === scene.id;

  // Header row: name or inline rename input
  const head = el("div", "set-row");

  if (isEditingThis) {
    const isRenamingThis = inFlightActionId === scene.id;
    const renameInput = el("input", "search");
    renameInput.type = "text";
    renameInput.value = scene.name;
    renameInput.maxLength = 80;
    renameInput.setAttribute("aria-label", `Rename scene ${scene.name}`);
    renameInput.disabled = isBusy;
    head.append(renameInput);

    let committing = false;
    let cancelled = false;

    const commitRename = async (val: string): Promise<void> => {
      if (committing || cancelled) return;
      committing = true;
      const trimmed = val.trim();
      if (!trimmed || trimmed === scene.name) {
        editingSceneId = null;
        draw(true);
        return;
      }
      inFlightActionId = scene.id;
      draw(true);
      try {
        const res = await safe("rename scene", () =>
          invoke<SceneSummary>("floaty_scene_rename", { id: scene.id, name: trimmed }),
        );
        if (res) {
          say(`renamed scene to '${res.name}'`);
          editingSceneId = null;
          await reloadScenes();
        } else {
          editingSceneId = null;
        }
      } finally {
        inFlightActionId = null;
        draw(true);
      }
    };

    const cancelRename = (): void => {
      if (committing) return;
      cancelled = true;
      editingSceneId = null;
      renameInput.blur();
      draw(true);
    };

    renameInput.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        renameInput.blur();
        void commitRename(renameInput.value);
      } else if (e.key === "Escape") {
        e.preventDefault();
        cancelRename();
      }
    });

    renameInput.addEventListener("blur", () => {
      if (!committing && !cancelled && editingSceneId === scene.id) {
        void commitRename(renameInput.value);
      }
    });

    // Auto-focus the rename field without stealing initial page focus if unmounted
    setTimeout(() => {
      if (renameInput.isConnected && !renameInput.disabled) {
        renameInput.focus();
        renameInput.select();
      }
    }, 0);

    item.append(head);

    const editActions = el("div", "set-actions");
    const saveRenameBtn = el("button", "pill small", isRenamingThis ? "saving…" : "save rename");
    const cancelRenameBtn = el("button", "pill small ghost", "cancel");

    saveRenameBtn.disabled = isBusy;
    cancelRenameBtn.disabled = isBusy;

    cancelRenameBtn.addEventListener("pointerdown", () => {
      cancelled = true;
    });

    saveRenameBtn.addEventListener("click", () => {
      renameInput.blur();
      void commitRename(renameInput.value);
    });

    cancelRenameBtn.addEventListener("click", () => {
      cancelRename();
    });

    editActions.append(saveRenameBtn, cancelRenameBtn);
    item.append(editActions);
    return item;
  }

  // Normal header
  const text = el("div", "set-text");
  const titleSpan = el("span", "set-label", scene.name);
  const countSpan = el(
    "span",
    "set-sub",
    `${scene.count} floatie${scene.count === 1 ? "" : "s"}${
      scene.updated_at ? ` · updated ${formatTimestamp(scene.updated_at)}` : ""
    }`,
  );
  text.append(titleSpan, countSpan);
  head.append(text);
  item.append(head);

  // Overwrite inline confirmation
  if (confirmingUpdateId === scene.id) {
    const isUpdatingThis = inFlightActionId === scene.id;
    const warn = el("p", "set-sub set-warn", "Overwrite this scene with current desktop layout?");
    const confirmActions = el("div", "set-actions");
    const confirmBtn = el(
      "button",
      "pill small danger-btn",
      isUpdatingThis ? "overwriting…" : "overwrite",
    );
    const cancelBtn = el("button", "pill small ghost", "cancel");

    confirmBtn.disabled = isBusy;
    cancelBtn.disabled = isBusy;

    confirmBtn.addEventListener("click", async () => {
      if (isBusy) return;
      inFlightActionId = scene.id;
      draw(true);
      try {
        const res = await safe("update scene", () =>
          invoke<SceneSummary>("floaty_scene_update", { id: scene.id }),
        );
        if (res) {
          say(`updated scene '${res.name}' (${res.count} floatie${res.count === 1 ? "" : "s"})`);
          confirmingUpdateId = null;
          await reloadScenes();
        }
      } finally {
        inFlightActionId = null;
        confirmingUpdateId = null;
        draw(true);
      }
    });

    cancelBtn.addEventListener("click", () => {
      confirmingUpdateId = null;
      draw(true);
    });

    confirmActions.append(confirmBtn, cancelBtn);
    item.append(warn, confirmActions);
    return item;
  }

  // Delete inline confirmation
  if (confirmingDeleteId === scene.id) {
    const isDeletingThis = inFlightActionId === scene.id;
    const warn = el("p", "set-sub set-warn", `Delete scene '${scene.name}'?`);
    const confirmActions = el("div", "set-actions");
    const confirmBtn = el(
      "button",
      "pill small danger-btn",
      isDeletingThis ? "deleting…" : "delete",
    );
    const cancelBtn = el("button", "pill small ghost", "cancel");

    confirmBtn.disabled = isBusy;
    cancelBtn.disabled = isBusy;

    confirmBtn.addEventListener("click", async () => {
      if (isBusy) return;
      inFlightActionId = scene.id;
      draw(true);
      try {
        const ok = await safe("delete scene", async () => {
          await invoke("floaty_scene_delete", { id: scene.id });
          return true;
        });
        if (ok) {
          say(`deleted scene '${scene.name}'`);
          confirmingDeleteId = null;
          await reloadScenes();
        }
      } finally {
        inFlightActionId = null;
        confirmingDeleteId = null;
        draw(true);
      }
    });

    cancelBtn.addEventListener("click", () => {
      confirmingDeleteId = null;
      draw(true);
    });

    confirmActions.append(confirmBtn, cancelBtn);
    item.append(warn, confirmActions);
    return item;
  }

  // Default actions: apply, update, rename, delete
  const isApplyingThis = inFlightActionId === scene.id;
  const actions = el("div", "set-actions");

  const applyBtn = el("button", "pill small", isApplyingThis ? "applying…" : "apply");
  const updateBtn = el("button", "pill small ghost", "update");
  const renameBtn = el("button", "pill small ghost", "rename");
  const deleteBtn = el("button", "pill small danger-btn", "delete");

  applyBtn.disabled = isBusy;
  updateBtn.disabled = isBusy;
  renameBtn.disabled = isBusy;
  deleteBtn.disabled = isBusy;

  applyBtn.addEventListener("click", async () => {
    if (isBusy) return;
    inFlightActionId = scene.id;
    draw(true);
    try {
      const report = await safe("apply scene", () =>
        invoke<SceneApplyReport>("floaty_scene_apply", { id: scene.id }),
      );
      if (report) {
        if (report.applied === 0) {
          if (report.missing > 0 && report.missing >= scene.count) {
            say(
              `applied scene '${report.name}': all ${report.missing} saved floatie${
                report.missing === 1 ? " is" : "s are"
              } gone — nothing to move`,
            );
          } else if (report.missing > 0) {
            say(
              `applied scene '${report.name}': layout already matches, ${report.missing} missing skipped`,
            );
          } else {
            say(`applied scene '${report.name}': no layout changes were needed`);
          }
        } else {
          const count = `${report.applied} floatie${report.applied === 1 ? "" : "s"} changed`;
          const missing = report.missing > 0 ? `, ${report.missing} missing skipped` : "";
          say(`applied scene '${report.name}': ${count}${missing}`);
        }
      } else {
        // `safe` already showed the reason in the error banner; the status line
        // must not keep claiming the previous success.
        say(`could not apply scene '${scene.name}'`);
      }
    } finally {
      inFlightActionId = null;
      draw(true);
    }
  });

  updateBtn.addEventListener("click", () => {
    confirmingUpdateId = scene.id;
    confirmingDeleteId = null;
    editingSceneId = null;
    draw(true);
  });

  renameBtn.addEventListener("click", () => {
    editingSceneId = scene.id;
    confirmingUpdateId = null;
    confirmingDeleteId = null;
    draw(true);
  });

  deleteBtn.addEventListener("click", () => {
    confirmingDeleteId = scene.id;
    confirmingUpdateId = null;
    editingSceneId = null;
    draw(true);
  });

  actions.append(applyBtn, updateBtn, renameBtn, deleteBtn);
  item.append(actions);
  return item;
}

export const scenesPane: Pane = {
  id: "scenes",
  label: "Scenes",
  title: "Scenes",
  hint: "Save, restore, and organize desktop layouts.",
  render(node) {
    host = node;
    draw();
  },
};
