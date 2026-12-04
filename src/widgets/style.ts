/**
 * Installing a widget's CSS without a `<style>` element.
 *
 * The installed build's CSP is `style-src 'self'`. That refuses a `<style>` element
 * a script creates, which was a plugin's only way to carry its own CSS — so a plugin
 * looked right in `tauri dev` (Vite serves the page with no CSP header) and unstyled in
 * the build (the tauri protocol adds it). Constructed stylesheets go through CSSOM,
 * which `style-src` does not govern, so this is the path that works in both.
 */

/**
 * Add one block of CSS to the page, as a constructed stylesheet when the engine has
 * them. Returns a function that removes it again.
 */
export function installStyles(css: string): () => void {
  if (typeof CSSStyleSheet === "function" && "replaceSync" in CSSStyleSheet.prototype) {
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(css);
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    return () => {
      document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== sheet);
    };
  }
  // Older engines only. Under the production CSP this fallback is inert, which is
  // exactly why the constructed path above is preferred.
  const style = document.createElement("style");
  style.textContent = css;
  document.head.append(style);
  return () => style.remove();
}

/**
 * Adopt the styles a plugin appended to its own widget as `<style>` elements.
 *
 * Existing plugins install their CSS that way, and under the production CSP those
 * elements never take effect: their `sheet` is null. Reading their text and installing
 * it through CSSOM keeps those plugins working without a new release of each one.
 * Elements the CSP did allow (`sheet` present, e.g. in dev) are left alone.
 *
 * Call after a mount resolves: every example appends its styles before it returns.
 * New plugins should call `api.style(id, css)` instead.
 */
export function adoptBlockedStyles(root: HTMLElement): () => void {
  const installed: Array<() => void> = [];
  for (const el of Array.from(root.querySelectorAll("style"))) {
    const style = el as HTMLStyleElement;
    if (style.sheet) continue;
    const css = style.textContent ?? "";
    // The element is inert under this CSP; taking it out keeps the page honest.
    style.remove();
    if (css.trim()) installed.push(installStyles(css));
  }
  return () => {
    for (const undo of installed) undo();
  };
}
