import "./style.css";
import { loadPlugins, pluginApi, pluginFor, widgetApi } from "./widgets/plugin";
import { adoptBlockedStyles } from "./widgets/style";
import { startHeartbeat } from "./widgets/lib";

const app = document.getElementById("app");
if (app) {
  // URL looks like index.html#/note/note-1 (hash routing survives tauri custom protocol)
  const parts = window.location.hash.replace(/^#\/?/, "").split("/");
  const [kind, id] = parts;
  if (kind !== "overlay" && !id) startHeartbeat(kind === "manager" ? "manager" : `page-${kind}`);
  if (kind === "overlay") {
    import("./overlay")
      .then((m) => m.mountOverlay(app))
      .catch((e) => {
        console.error("failed to mount overlay", e);
      });
  } else if (kind === "palette") {
    // its own window, and the only page with nothing to look up in the plugin
    // registry: everything it draws comes from floaty_palette_search
    import("./palette")
      .then((m) => m.mountPalette(app))
      .catch((e) => {
        console.error("failed to mount palette", e);
      });
  } else {
    if (id) startHeartbeat(`widget-${id}`);
    void loadPlugins().then(() => {
      const plugin = pluginFor(kind);
      if (!plugin || !id) return;
      // A plugin that appends <style> instead of calling api.style is refused by the
      // production CSP; adopt it here too, since this window draws a widget directly.
      void Promise.resolve(plugin.mount(app, id, pluginApi(kind))).then(() =>
        adoptBlockedStyles(app),
      );
    });
  }
  // "manager" hidden window and unknown routes intentionally render nothing
}
