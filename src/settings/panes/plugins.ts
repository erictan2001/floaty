/**
 * Plugins: every kind floaty knows, in two short lists — the built-ins, then the
 * ones the user installed — with an on/off switch and the settings that belong
 * to that plugin alone (a visualizer's gain, the folder Live2D scans).
 *
 * The kind badge is not repeated here: the list is grouped by origin already, and
 * a plugin's name is what a person looks for. Settings that apply to every
 * desktop item live in Motion; `getSharedRow` still hands a plugin a row for one.
 */

import { invoke } from "@tauri-apps/api/core";
import { pluginFor, type PluginSettingsContext } from "../../widgets/plugin";
import type { PluginManifestEntry } from "../../widgets/pluginManifest";
import { safe, showError } from "../api";
import { action, actionRow, card, el, emptyState, group, switchInput, textBlock } from "../dom";
import type { Pane } from "../pane";
import { sharedRow } from "../params";
import {
  plugins,
  reloadPlugins,
  reloadWidgets,
  rescanPlugins,
  setPluginEnabled,
  settings,
  updateSettings,
} from "../store";

let host: HTMLElement | undefined;
let status: HTMLElement | undefined;
/** The last action's news. Kept across a redraw, because reloading the list is
 *  exactly what the action does — a line that vanished with the reload was a
 *  line nobody ever read. */
let message = "";

function say(text: string): void {
  message = text;
  if (status?.isConnected) status.textContent = text;
}

function draw(): void {
  if (!host || !host.isConnected) return;
  host.innerHTML = "";
  const all = plugins();
  host.append(
    tools(),
    statusLine(),
    pluginGroup(
      "Built in",
      all.filter((entry) => entry.source !== "installed"),
    ),
    pluginGroup(
      "Installed",
      all.filter((entry) => entry.source === "installed"),
      "Plugins you added. Removing one recycles its folder; its floaties go with it.",
    ),
  );
}

/** Install, open the folder, rescan: three buttons, no section of their own. */
function tools(): HTMLElement {
  const row = actionRow();
  row.classList.add("set-toolbar");
  row.append(
    action("install .zip…", installFromArchive, { busyLabel: "installing…" }),
    action(
      "open plugin folder",
      () => safe("open plugin folder", () => invoke("floaty_open_plugins_dir")),
      { cls: "pill ghost" },
    ),
    action(
      "rescan",
      async () => {
        const rejected = await rescanPlugins();
        if (rejected === undefined) return;
        say(
          rejected.length === 0 ? "all plugin folders loaded" : `rejected: ${rejected.join(" | ")}`,
        );
        await reloadPlugins();
        await reloadWidgets();
      },
      { cls: "pill ghost", busyLabel: "rescanning…" },
    ),
  );
  return row;
}

function statusLine(): HTMLElement {
  status = el("p", "set-sub set-status", message);
  return status;
}

function pluginGroup(
  title: string,
  entries: PluginManifestEntry[],
  noteText?: string,
): HTMLElement {
  const section = group(entries.length > 0 ? `${title} (${entries.length})` : title, noteText);
  if (entries.length === 0) {
    section.body.append(emptyState("nothing here yet"));
    return section.root;
  }
  for (const entry of entries) section.body.append(pluginCard(entry));
  return section.root;
}

function pluginCard(entry: PluginManifestEntry): HTMLElement {
  const item = card(true);
  const head = el("div", "set-row");
  const meta =
    entry.source === "installed"
      ? [
          entry.version ? `v${entry.version}` : "",
          entry.author ? `by ${entry.author}` : "",
          `API ${entry.api_version}`,
        ]
          .filter(Boolean)
          .join(" · ")
      : "";
  const text = textBlock(entry.name, entry.description);
  if (meta) text.append(el("span", "set-meta", meta));
  head.append(
    text,
    switchInput(
      entry.enabled,
      (on, input) => {
        input.disabled = true;
        void setPluginEnabled(entry.id, on).finally(() => {
          input.disabled = false;
        });
      },
      `Enable ${entry.name}`,
    ),
  );
  item.append(head);

  // Only an installed plugin has code to trust and a folder to take away: a
  // built-in is floaty itself, and the switch above is how it is turned off.
  if (entry.source === "installed") {
    const escalations = entry.pending_permissions ?? [];
    if (!entry.trusted) {
      const warning =
        escalations.length > 0
          ? `Needs re-approval — this update requests new permissions: ${escalations.join("; ")}. Its floaties will not mount until you re-approve it.`
          : "Not approved — its floaties will not mount until you approve it.";
      item.append(el("p", "set-sub set-warn", warning));
    }
    const plugin = pluginFor(entry.id);
    addPluginSettings(item, plugin);

    const approveLabel = entry.trusted
      ? "withdraw approval"
      : escalations.length > 0
        ? "re-approve plugin"
        : "approve plugin";
    const controls = actionRow();
    controls.append(
      action(approveLabel, () => setPluginTrusted(entry, !entry.trusted), {
        cls: "pill ghost",
        busyLabel: entry.trusted ? "withdrawing…" : "approving…",
      }),
      action("remove plugin", () => removePlugin(entry), {
        cls: "pill danger-btn",
        busyLabel: "removing…",
      }),
    );
    item.append(controls);
    return item;
  }

  addPluginSettings(item, pluginFor(entry.id));
  return item;
}

/** A plugin's own controls, when it has any. */
function addPluginSettings(item: HTMLElement, plugin: ReturnType<typeof pluginFor>): void {
  if (!plugin?.renderSettings) return;
  const ctx: PluginSettingsContext = {
    getSettings: settings,
    getSharedRow: sharedRow,
    safe,
    showError,
    refreshWidgets: reloadWidgets,
    updateSettings,
  };
  void plugin.renderSettings(item, ctx);
}

/**
 * Approve an installed plugin's code, or take the approval back.
 *
 * The backend records the fingerprint of the folder as it is now; withdrawing
 * forgets it, so the widgets stop mounting (they are not removed — approving again
 * brings them back).
 */
async function setPluginTrusted(entry: PluginManifestEntry, trusted: boolean): Promise<void> {
  const done = await safe("set plugin approval", () =>
    invoke<null>("floaty_plugin_trust", { id: entry.id, trusted }),
  );
  if (done === undefined) return;
  say(trusted ? `approved ${entry.id}` : `approval withdrawn for ${entry.id}`);
  await reloadPlugins();
  await reloadWidgets();
}

/** What the backend reports about one install. */
interface PluginInstallReport {
  id: string;
  name: string;
  version: string;
  files: number;
  replaced: boolean;
}

/** What the backend reports about one removal. */
interface PluginUninstallReport {
  id: string;
  files: number;
  recycled_to: string;
}

/**
 * Install a plugin from a zip the user picked. The backend reads the archive and asks in a
 * native dialog what it is: the same reading that would install it, so what is offered and
 * what lands cannot disagree. It installs only on a yes there.
 */
async function installFromArchive(): Promise<void> {
  const picked = await safe("pick plugin archive", async () => {
    const { open } = await import("@tauri-apps/plugin-dialog");
    return open({
      multiple: false,
      title: "a plugin archive",
      filters: [{ name: "plugin archive", extensions: ["zip"] }],
    });
  });
  if (typeof picked !== "string" || !picked) return;

  const done = await safe("install plugin", () =>
    invoke<PluginInstallReport>("floaty_install_plugin", { path: picked }),
  );
  if (!done) return;
  say(
    `${done.replaced ? "replaced" : "installed"} ${done.name} v${done.version} (${done.files} files)`,
  );
  await reloadPlugins();
  await reloadWidgets();
}

/**
 * Take a plugin off the desktop. The backend asks, in a native dialog, whether its floaties
 * go with it: a record whose kind is no longer in the manifest is drawn by a build that has
 * no idea what it is, so the answer is the person's, not the page's.
 */
async function removePlugin(entry: PluginManifestEntry): Promise<void> {
  const done = await safe("remove plugin", () =>
    invoke<PluginUninstallReport>("floaty_uninstall_plugin", { id: entry.id }),
  );
  if (!done) return;
  say(`removed ${done.id} (${done.files} files, floaties and all)`);
  await reloadPlugins();
  await reloadWidgets();
}

export const pluginsPane: Pane = {
  id: "plugins",
  label: "Plugins",
  title: "Plugins",
  hint: "Turning one off hides its floaties and its add button. Nothing is deleted.",
  render(node) {
    host = node;
    draw();
  },
};
