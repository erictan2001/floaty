// Zen — an example floaty plugin that reads from the internet.
//
// Its one outside request is declared in plugin.json, under "sources": a name, an https
// address and how often it may be fetched. This module asks for the text by that name, and
// floaty fetches it, at most once per "every" seconds, however often it is asked. The address
// is not in this file and cannot be changed from it: a plugin can ask for a source it
// declared, and for nothing else.

const CSS = `
  .zen-wrap {
    position: relative; width: 100%; height: 100%; box-sizing: border-box;
    display: flex; flex-direction: column; align-items: center; justify-content: center;
    gap: 6px; padding: 12px 14px; border-radius: 16px; overflow: hidden;
    font-family: ui-sans-serif, system-ui, "Segoe UI", sans-serif;
    background: linear-gradient(160deg, rgba(34,32,66,.92), rgba(22,21,44,.94));
    color: #f4f3ff; border: 1px solid rgba(255,255,255,.12);
    box-shadow: var(--card-shadow, 0 5px 16px rgba(20,16,40,.2));
  }
  .zen-title { font-size: 11px; letter-spacing: .12em; text-transform: uppercase; opacity: .6; }
  .zen-text { font-size: 15px; line-height: 1.35; text-align: center; }
  .zen-text.zen-failed { font-size: 12px; opacity: .6; }
`;

// The source's "every", in milliseconds. Asking more often costs nothing: floaty answers
// from what it already has until the source may be fetched again.
const EVERY_MS = 5 * 60 * 1000;

export default {
  async mount(root, id, api) {
    // apiVersion 4: the production build's CSP refuses a <style> element created by a
    // script, so the CSS goes through the api (a constructed stylesheet) instead.
    api.style(id, CSS);

    const wrap = document.createElement("div");
    wrap.className = "zen-wrap";
    const title = document.createElement("div");
    title.className = "zen-title";
    title.textContent = "github zen";
    const text = document.createElement("div");
    text.className = "zen-text";
    wrap.append(title, text);
    root.append(wrap);

    const rec = await api.record.load(id);
    if (!rec) {
      api.log(`zen ${id}: record not found`);
      return;
    }

    // The answer is the source's text, so it goes in as text and never as markup.
    const show = async () => {
      try {
        text.classList.remove("zen-failed");
        text.textContent = (await api.source("zen")).trim();
      } catch (e) {
        text.classList.add("zen-failed");
        text.textContent = `no answer: ${e}`;
      }
    };
    void show();
    api.every(id, EVERY_MS, show);

    api.enableDrag(wrap, rec);
    api.addPinMenu(wrap, () => rec);
    api.addResizeHandle(wrap, rec);
  },
};
