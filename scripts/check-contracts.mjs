#!/usr/bin/env node
/**
 * Cross-boundary mechanical contract checks for Floaty.
 *
 * Catches silent drift across layers that neither `tsc` nor `cargo check` sees:
 *   1. IPC contract: every `invoke("floaty_...", ...)` in `src/` and `verify/`
 *      (plus `ALLOWED_PLUGIN_COMMANDS`) matches a registered Rust `#[tauri::command]`
 *      in `generate_handler![]`, and literal arg objects match its parameter names
 *      and required parameters.
 *   2. Capability coverage: every runtime window label is covered by at least one
 *      manifest in `src-tauri/capabilities/*.json`.
 *   3. Probe assertion safety: `check(...)` in `verify/*.mjs` never passes a string
 *      literal as its first argument (reversed `check(desc, cond)`).
 *   4. Single-owner invariant: `listen("floaty-settings-changed")` lives only in
 *      `src/widgets/theme.ts` (`docs/INVARIANTS.md`).
 *   5. Doc link integrity: every relative Markdown link and `#heading` anchor in
 *      repo docs points to a real file and heading.
 *
 * Run via `npm run check:contracts` (and automatically inside `npm run lint` / `build`).
 */

import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const DEFAULT_ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** Convert Rust snake_case parameter name to Tauri's default camelCase JS key. */
export function snakeToCamel(name) {
  return name.replace(/_([a-z0-9])/g, (_, ch) => ch.toUpperCase());
}

/** Walk a directory recursively, returning relative POSIX-style paths matching `pred`. */
function walk(root, subDir, pred, out = []) {
  const dir = subDir ? join(root, subDir) : root;
  if (!existsSync(dir)) return out;
  for (const entry of readdirSync(dir)) {
    if (entry === "node_modules" || entry === "target" || entry === "dist" || entry === ".git") {
      continue;
    }
    const full = join(dir, entry);
    const rel = relative(root, full).replace(/\\/g, "/");
    const st = statSync(full);
    if (st.isDirectory()) {
      walk(root, rel, pred, out);
    } else if (pred(rel)) {
      out.push(rel);
    }
  }
  return out;
}

/** Strip JS/TS single-line and multi-line comments while preserving line count and string contents. */
export function stripJsComments(source) {
  let out = "";
  let i = 0;
  let state = "code"; // code | single | double | template | line | block
  while (i < source.length) {
    const ch = source[i];
    const next = source[i + 1];
    if (state === "code") {
      if (ch === "/" && next === "/") {
        state = "line";
        out += "  ";
        i += 2;
      } else if (ch === "/" && next === "*") {
        state = "block";
        out += "  ";
        i += 2;
      } else if (ch === "'") {
        state = "single";
        out += ch;
        i += 1;
      } else if (ch === '"') {
        state = "double";
        out += ch;
        i += 1;
      } else if (ch === "`") {
        state = "template";
        out += ch;
        i += 1;
      } else {
        out += ch;
        i += 1;
      }
    } else if (state === "line") {
      if (ch === "\n") {
        state = "code";
        out += "\n";
      } else {
        out += " ";
      }
      i += 1;
    } else if (state === "block") {
      if (ch === "*" && next === "/") {
        state = "code";
        out += "  ";
        i += 2;
      } else {
        out += ch === "\n" ? "\n" : " ";
        i += 1;
      }
    } else if (state === "single" || state === "double" || state === "template") {
      const quote = state === "single" ? "'" : state === "double" ? '"' : "`";
      if (ch === "\\" && i + 1 < source.length) {
        out += ch + next;
        i += 2;
      } else if (ch === quote) {
        state = "code";
        out += ch;
        i += 1;
      } else {
        out += ch;
        i += 1;
      }
    }
  }
  return out;
}

/** 1-based line number of character offset `pos` in `text`. */
function lineOf(text, pos) {
  let line = 1;
  for (let i = 0; i < pos && i < text.length; i += 1) {
    if (text[i] === "\n") line += 1;
  }
  return line;
}

/** Parse balanced delimiter content starting at `openIndex` (which must be `openCh`). */
function matchBalanced(text, openIndex, openCh, closeCh) {
  let depth = 0;
  let state = "code";
  for (let i = openIndex; i < text.length; i += 1) {
    const ch = text[i];
    if (state === "code") {
      if (ch === "'" || ch === '"' || ch === "`") {
        state = ch;
      } else if (ch === openCh) {
        depth += 1;
      } else if (ch === closeCh) {
        depth -= 1;
        if (depth === 0) return i;
      }
    } else if (ch === "\\") {
      i += 1;
    } else if (ch === state) {
      state = "code";
    }
  }
  return -1;
}

/** Split top-level comma-separated items inside a paren/brace/angle-bracket list. */
function splitTopLevel(body) {
  const parts = [];
  let cur = "";
  let paren = 0;
  let brace = 0;
  let bracket = 0;
  let angle = 0;
  let str = null;
  for (let i = 0; i < body.length; i += 1) {
    const ch = body[i];
    if (str) {
      cur += ch;
      if (ch === "\\") {
        cur += body[i + 1] ?? "";
        i += 1;
      } else if (ch === str) {
        str = null;
      }
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      str = ch;
      cur += ch;
    } else if (ch === "(") {
      paren += 1;
      cur += ch;
    } else if (ch === ")") {
      paren = Math.max(0, paren - 1);
      cur += ch;
    } else if (ch === "{") {
      brace += 1;
      cur += ch;
    } else if (ch === "}") {
      brace = Math.max(0, brace - 1);
      cur += ch;
    } else if (ch === "[") {
      bracket += 1;
      cur += ch;
    } else if (ch === "]") {
      bracket = Math.max(0, bracket - 1);
      cur += ch;
    } else if (ch === "<") {
      angle += 1;
      cur += ch;
    } else if (ch === ">") {
      angle = Math.max(0, angle - 1);
      cur += ch;
    } else if (ch === "," && paren === 0 && brace === 0 && bracket === 0 && angle === 0) {
      if (cur.trim()) parts.push(cur.trim());
      cur = "";
    } else {
      cur += ch;
    }
  }
  if (cur.trim()) parts.push(cur.trim());
  return parts;
}

// ------------------------------------------------------------ 1. IPC contract --

const INJECTED_RUST_TYPES = [
  /\bAppHandle\b/,
  /\bWebviewWindow\b/,
  /\bWindow\b/,
  /\bState\s*</,
  /\bRequest\b/,
  /\bChannel\s*</,
];

/**
 * Parse all `#[tauri::command]` functions in `rustSources` (array of `{ path, text }`)
 * and the `generate_handler![...]` list in `libRsText`.
 */
export function parseRustCommands(libRsText, rustSources) {
  const handlerMatch = libRsText.match(/tauri::generate_handler!\s*\[([\s\S]*?)\]/);
  if (!handlerMatch) {
    throw new Error("src-tauri/src/lib.rs: no tauri::generate_handler![...] block found");
  }
  const registered = new Set(
    handlerMatch[1]
      .replace(/\/\/[^\n]*/g, "")
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean)
      .map((s) => s.split("::").pop()),
  );

  const commands = new Map();
  for (const { path, text } of rustSources) {
    const clean = text.replace(/\/\/[^\n]*/g, "");
    const re =
      /#\[tauri::command(?:\(([^)]*)\))?\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([a-zA-Z_]\w*)\s*\(/g;
    let m;
    while ((m = re.exec(clean)) !== null) {
      const attrArgs = m[1] ?? "";
      const fnName = m[2];
      const snakeCase = /rename_all\s*=\s*"snake_case"/.test(attrArgs);
      const openParen = m.index + m[0].length - 1;
      const closeParen = matchBalanced(clean, openParen, "(", ")");
      if (closeParen === -1) continue;
      const rawParams = clean.slice(openParen + 1, closeParen);
      const params = [];
      for (const item of splitTopLevel(rawParams)) {
        const stripped = item.replace(/^#\[[^\]]*\]\s*/g, "").trim();
        const colon = stripped.indexOf(":");
        if (colon === -1) continue;
        const rawName = stripped
          .slice(0, colon)
          .replace(/^\s*mut\s+/, "")
          .trim();
        const rawType = stripped.slice(colon + 1).trim();
        if (INJECTED_RUST_TYPES.some((pat) => pat.test(rawType))) continue;
        const jsName = snakeCase ? rawName : snakeToCamel(rawName);
        const optional = /^Option\s*</.test(rawType);
        params.push({ rustName: rawName, jsName, optional });
      }
      commands.set(fnName, { file: path, params });
    }
  }
  return { registered, commands };
}

/**
 * Extract `invoke("floaty_...", ...)` and `tryInvoke("floaty_...", ...)` calls from JS/TS source.
 * Returns `{ cmd, line, argKeys: string[] | null, hasSpread: boolean, hasArg: boolean }[]`.
 */
export function extractInvokeCalls(source) {
  const clean = stripJsComments(source);
  const calls = [];
  const re = /\b(?:invoke|tryInvoke)\s*(?:<[^()]*>)?\s*\(\s*["'](floaty_[a-z0-9_]+)["']/g;
  let m;
  while ((m = re.exec(clean)) !== null) {
    const cmd = m[1];
    const openParen = clean.indexOf("(", m.index);
    const closeParen = matchBalanced(clean, openParen, "(", ")");
    if (closeParen === -1) continue;
    const argsList = splitTopLevel(clean.slice(openParen + 1, closeParen));
    const line = lineOf(clean, m.index);
    if (argsList.length < 2) {
      calls.push({ cmd, line, hasArg: false, argKeys: [], hasSpread: false });
      continue;
    }
    const second = argsList[1].trim();
    if (second.startsWith("{") && second.endsWith("}")) {
      const inner = second.slice(1, -1).trim();
      const props = splitTopLevel(inner);
      let hasSpread = false;
      const argKeys = [];
      for (const prop of props) {
        if (prop.startsWith("...")) {
          hasSpread = true;
          continue;
        }
        const keyMatch = prop.match(/^(?:["']([^"']+)["']|([A-Za-z_$][\w$]*))\s*(?::|$)/);
        if (keyMatch) {
          argKeys.push(keyMatch[1] ?? keyMatch[2]);
        }
      }
      calls.push({ cmd, line, hasArg: true, argKeys, hasSpread });
    } else {
      // Dynamic variable passed as payload — command name is still checked.
      calls.push({ cmd, line, hasArg: true, argKeys: null, hasSpread: true });
    }
  }
  return calls;
}

export function checkIpcContracts(root = DEFAULT_ROOT) {
  const problems = [];
  const rustFiles = walk(root, "src-tauri/src", (rel) => rel.endsWith(".rs"));
  const libRs = readFileSync(join(root, "src-tauri/src/lib.rs"), "utf8");
  const rustSources = rustFiles.map((rel) => ({
    path: rel,
    text: readFileSync(join(root, rel), "utf8"),
  }));
  const { registered, commands } = parseRustCommands(libRs, rustSources);

  // Every registered command must have a parsed definition.
  for (const name of registered) {
    if (!commands.has(name)) {
      problems.push(`ipc: "${name}" is in generate_handler![] but no #[tauri::command] fn found`);
    }
  }

  // Check ALLOWED_PLUGIN_COMMANDS in src/widgets/plugin.ts.
  const pluginTs = readFileSync(join(root, "src/widgets/plugin.ts"), "utf8");
  const allowMatch = pluginTs.match(/ALLOWED_PLUGIN_COMMANDS[\s\S]*?new Set\(\[([\s\S]*?)\]\)/);
  if (!allowMatch) {
    problems.push("ipc: could not locate ALLOWED_PLUGIN_COMMANDS in src/widgets/plugin.ts");
  } else {
    for (const m of allowMatch[1].matchAll(/"([a-z0-9_]+)"/g)) {
      if (!registered.has(m[1])) {
        problems.push(
          `ipc: ALLOWED_PLUGIN_COMMANDS lists "${m[1]}" which is not registered in generate_handler![]`,
        );
      }
    }
  }

  // Check every invoke("floaty_...", ...) in src/ (non-test) and verify/ (non-test).
  const tsFiles = [
    ...walk(root, "src", (rel) => rel.endsWith(".ts") && !rel.endsWith(".test.ts")),
    ...walk(root, "verify", (rel) => rel.endsWith(".mjs") && !rel.endsWith(".test.mjs")),
  ];
  let checkedCalls = 0;
  for (const rel of tsFiles) {
    const source = readFileSync(join(root, rel), "utf8");
    for (const call of extractInvokeCalls(source)) {
      checkedCalls += 1;
      if (!registered.has(call.cmd)) {
        problems.push(
          `ipc: ${rel}:${call.line} invokes "${call.cmd}" which is not in generate_handler![]`,
        );
        continue;
      }
      const def = commands.get(call.cmd);
      if (!def || call.argKeys === null || call.hasSpread) continue;
      const validKeys = new Set(def.params.map((p) => p.jsName));
      for (const key of call.argKeys) {
        if (!validKeys.has(key)) {
          problems.push(
            `ipc: ${rel}:${call.line} passes unknown arg "${key}" to "${call.cmd}" (expected: ${
              def.params.map((p) => p.jsName).join(", ") || "none"
            })`,
          );
        }
      }
      const passed = new Set(call.argKeys);
      for (const param of def.params) {
        if (!param.optional && !passed.has(param.jsName)) {
          problems.push(
            `ipc: ${rel}:${call.line} omits required arg "${param.jsName}" for "${call.cmd}"`,
          );
        }
      }
    }
  }
  return { problems, registeredCount: registered.size, checkedCalls };
}

// ------------------------------------------------------ 2. Capability coverage --

const REQUIRED_WINDOW_LABELS = [
  "desktop-overlay",
  "desktop-overlay-1",
  "top-overlay",
  "top-overlay-1",
  "settings",
  "palette",
  "manager",
  "widget-sample",
];

function globToRegex(pattern) {
  const escaped = pattern.replace(/[.+?^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*");
  return new RegExp(`^${escaped}$`);
}

export function checkCapabilityCoverage(root = DEFAULT_ROOT) {
  const problems = [];
  const capFiles = walk(root, "src-tauri/capabilities", (rel) => rel.endsWith(".json"));
  const matchers = [];
  for (const rel of capFiles) {
    const json = JSON.parse(readFileSync(join(root, rel), "utf8"));
    for (const pattern of json.windows ?? []) {
      matchers.push({ file: rel, pattern, re: globToRegex(pattern) });
    }
  }
  const labels = new Set(REQUIRED_WINDOW_LABELS);
  for (const rel of walk(root, "src-tauri/src", (r) => r.endsWith(".rs"))) {
    const text = readFileSync(join(root, rel), "utf8").replace(/\/\/[^\n]*/g, "");
    for (const m of text.matchAll(/WebviewWindowBuilder::new\s*\([^,]+,\s*"([a-z0-9_-]+)"/g)) {
      labels.add(m[1]);
    }
  }
  for (const label of labels) {
    if (!matchers.some((m) => m.re.test(label))) {
      problems.push(
        `capabilities: runtime window "${label}" is not matched by any file in src-tauri/capabilities/*.json`,
      );
    }
  }
  return { problems, capabilityFiles: capFiles.length };
}

// ------------------------------------------------- 6. Probe stub shape sync --

export function checkProbeStubShapes(root = DEFAULT_ROOT) {
  const problems = [];
  const themeSrc = readFileSync(join(root, "src/widgets/theme.ts"), "utf8");
  const iface = themeSrc.match(/export interface FloatSettings\s*\{([\s\S]*?)\n\}/);
  if (!iface) {
    return { problems: ["stubs: could not parse FloatSettings interface in src/widgets/theme.ts"] };
  }
  const cleanIface = stripJsComments(iface[1]);
  const settingsKeys = [...cleanIface.matchAll(/^\s*([a-z_][a-z0-9_]*)\??\s*:/gm)].map((m) => m[1]);
  for (const stubFile of ["verify/panes.mjs", "verify/trail-page.mjs"]) {
    const text = readFileSync(join(root, stubFile), "utf8");
    const missing = settingsKeys.filter((k) => !new RegExp(`\\b${k}\\s*:`).test(text));
    if (missing.length > 0) {
      problems.push(
        `stubs: ${stubFile} mock FloatSettings is missing key(s): ${missing.join(", ")}`,
      );
    }
  }
  return { problems };
}

// --------------------------------------------------- 3. Probe check() ordering --

/** Find any `check("string", ...)` call in a probe file where arg 1 is a string literal. */
export function findReversedProbeChecks(source) {
  const clean = stripJsComments(source);
  const hits = [];
  const re = /\bcheck\s*\(/g;
  let m;
  while ((m = re.exec(clean)) !== null) {
    // Ignore declarations like `const check = (` or method/property calls `foo.check(`.
    const before = clean.slice(Math.max(0, m.index - 12), m.index);
    if (/(?:const|let|var|function)\s+$/.test(before) || /\.\s*$/.test(before)) continue;
    const afterOpen = clean.slice(m.index + m[0].length);
    const trimmed = afterOpen.trimStart();
    if (trimmed.startsWith('"') || trimmed.startsWith("'") || trimmed.startsWith("`")) {
      hits.push(lineOf(clean, m.index));
    }
  }
  return hits;
}

export function checkProbeAssertions(root = DEFAULT_ROOT) {
  const problems = [];
  const files = walk(root, "verify", (rel) => rel.endsWith(".mjs") && !rel.endsWith(".test.mjs"));
  for (const rel of files) {
    const source = readFileSync(join(root, rel), "utf8");
    for (const line of findReversedProbeChecks(source)) {
      problems.push(
        `probes: ${rel}:${line} passes a string literal as the first argument to check() — signature is check(ok, what, detail?)`,
      );
    }
  }
  return { problems, probeFiles: files.length };
}

// -------------------------------------- 4. Single-owner settings listener rule --

export function checkSettingsListenerOwner(root = DEFAULT_ROOT) {
  const problems = [];
  const files = walk(root, "src", (rel) => rel.endsWith(".ts") && !rel.endsWith(".test.ts"));
  const re = /\blisten\s*(?:<[^()]*>)?\s*\(\s*["']floaty-settings-changed["']/g;
  for (const rel of files) {
    if (rel === "src/widgets/theme.ts") continue;
    const clean = stripJsComments(readFileSync(join(root, rel), "utf8"));
    let m;
    while ((m = re.exec(clean)) !== null) {
      problems.push(
        `invariant: ${rel}:${lineOf(clean, m.index)} registers a duplicate listen("floaty-settings-changed") — subscribe via onSettings() in src/widgets/theme.ts (docs/INVARIANTS.md)`,
      );
    }
  }
  return { problems };
}

// ------------------------------------------------------ 5. Markdown link check --

/** GitHub-style heading slug for anchor verification. */
export function slugifyHeading(text) {
  return text
    .trim()
    .toLowerCase()
    .replace(/`([^`]+)`/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/[*_~]/g, "")
    .replace(/[^\p{L}\p{N}\s-]/gu, "")
    .replace(/\s+/g, "-");
}

function headingsIn(markdown) {
  const slugs = new Set();
  const counts = new Map();
  let inFence = false;
  for (const line of markdown.split(/\r?\n/)) {
    if (/^\s*(?:```|~~~)/.test(line)) {
      inFence = !inFence;
      continue;
    }
    if (inFence) continue;
    const m = line.match(/^#{1,6}\s+(.+?)\s*#*$/);
    if (!m) continue;
    const base = slugifyHeading(m[1]);
    const n = counts.get(base) ?? 0;
    counts.set(base, n + 1);
    slugs.add(n === 0 ? base : `${base}-${n}`);
  }
  return slugs;
}

/** Extract `[label](target)` links outside fenced code blocks and inline backticks. */
export function extractMarkdownLinks(markdown) {
  const links = [];
  let inFence = false;
  const lines = markdown.split(/\r?\n/);
  for (let idx = 0; idx < lines.length; idx += 1) {
    const line = lines[idx];
    if (/^\s*(?:```|~~~)/.test(line)) {
      inFence = !inFence;
      continue;
    }
    if (inFence) continue;
    // Strip inline code spans so `[foo](bar)` inside backticks is ignored.
    const cleaned = line.replace(/`[^`]*`/g, "");
    for (const m of cleaned.matchAll(/(!)?\[[^\]]*\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g)) {
      links.push({ line: idx + 1, target: m[2] });
    }
  }
  return links;
}

export function checkMarkdownLinks(root = DEFAULT_ROOT) {
  const problems = [];
  const docFiles = walk(root, "", (rel) => rel.endsWith(".md") && !rel.startsWith(".github/"));
  const headingCache = new Map();
  const getHeadings = (fullPath) => {
    if (!headingCache.has(fullPath)) {
      headingCache.set(fullPath, headingsIn(readFileSync(fullPath, "utf8")));
    }
    return headingCache.get(fullPath);
  };

  let checkedLinks = 0;
  for (const rel of docFiles) {
    const full = join(root, rel);
    const md = readFileSync(full, "utf8");
    for (const { line, target } of extractMarkdownLinks(md)) {
      if (/^(?:https?:|mailto:|file:|data:)/i.test(target)) continue;
      checkedLinks += 1;
      const hashIdx = target.indexOf("#");
      const rawPath = hashIdx === -1 ? target : target.slice(0, hashIdx);
      const anchor = hashIdx === -1 ? "" : target.slice(hashIdx + 1).toLowerCase();
      const targetFull = rawPath ? resolve(dirname(full), decodeURIComponent(rawPath)) : full;
      if (!existsSync(targetFull)) {
        problems.push(`docs: ${rel}:${line} links to missing path "${target}"`);
        continue;
      }
      if (anchor && targetFull.endsWith(".md")) {
        const slugs = getHeadings(targetFull);
        if (!slugs.has(anchor)) {
          problems.push(
            `docs: ${rel}:${line} links to missing heading "#${anchor}" in "${target}"`,
          );
        }
      }
    }
  }
  return { problems, docFiles: docFiles.length, checkedLinks };
}

// --------------------------------------------------------- 7. Code <-> Doc sync --

export function checkDocSync(root = DEFAULT_ROOT) {
  const problems = [];

  // 7a. Every built-in widget kind in plugins.rs must appear in docs/ARCHITECTURE.md.
  const pluginsRs = readFileSync(join(root, "src-tauri/src/plugins.rs"), "utf8");
  const archMd = readFileSync(join(root, "docs/ARCHITECTURE.md"), "utf8");
  for (const m of pluginsRs.matchAll(/^\s{8}id: "([a-z0-9_-]+)",$/gm)) {
    const kind = m[1];
    if (!new RegExp(`\\|\\s*\`${kind}\`\\s*\\|`).test(archMd)) {
      problems.push(
        `doc-sync: built-in kind "${kind}" in src-tauri/src/plugins.rs is missing from docs/ARCHITECTURE.md`,
      );
    }
  }

  // 7b. Every capability manifest in src-tauri/capabilities/*.json must be listed in SECURITY.md.
  const securityMd = readFileSync(join(root, "SECURITY.md"), "utf8");
  for (const rel of walk(root, "src-tauri/capabilities", (r) => r.endsWith(".json"))) {
    const shortRef = rel.replace(/^src-tauri\//, "");
    if (!securityMd.includes(shortRef)) {
      problems.push(`doc-sync: capability file "${shortRef}" is not documented in SECURITY.md`);
    }
  }

  // 7c. Every verify:* probe script running verify/*.mjs in package.json must appear in verify/README.md.
  const pkg = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));
  const verifyReadme = readFileSync(join(root, "verify/README.md"), "utf8");
  for (const [scriptName, cmd] of Object.entries(pkg.scripts ?? {})) {
    if (!scriptName.startsWith("verify:") || scriptName === "verify:app-ready") continue;
    if (!String(cmd).includes("verify/")) continue;
    if (!verifyReadme.includes(scriptName)) {
      problems.push(
        `doc-sync: npm script "${scriptName}" in package.json is not documented in verify/README.md`,
      );
    }
  }

  // 7d. No orphan living docs: every docs/*.md (outside docs/adr/) must be linked from README.md or AGENTS.md.
  const indexText =
    readFileSync(join(root, "README.md"), "utf8") +
    "\n" +
    readFileSync(join(root, "AGENTS.md"), "utf8");
  for (const entry of readdirSync(join(root, "docs"))) {
    if (!entry.endsWith(".md")) continue;
    const rel = `docs/${entry}`;
    if (!indexText.includes(rel)) {
      problems.push(
        `doc-sync: "${rel}" is an unindexed doc (link it from README.md or AGENTS.md, or remove it if one-off)`,
      );
    }
  }

  return { problems };
}

// ------------------------------------------------------------------------ main --

export function runAllChecks(root = DEFAULT_ROOT) {
  const ipc = checkIpcContracts(root);
  const caps = checkCapabilityCoverage(root);
  const probes = checkProbeAssertions(root);
  const listener = checkSettingsListenerOwner(root);
  const docs = checkMarkdownLinks(root);
  const stubs = checkProbeStubShapes(root);
  const docSync = checkDocSync(root);
  const problems = [
    ...ipc.problems,
    ...caps.problems,
    ...probes.problems,
    ...listener.problems,
    ...docs.problems,
    ...stubs.problems,
    ...docSync.problems,
  ];
  return { problems, ipc, caps, probes, docs };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const result = runAllChecks();
  if (result.problems.length > 0) {
    console.error(`contract check failed (${result.problems.length} problem(s)):`);
    for (const p of result.problems) console.error(`  - ${p}`);
    process.exit(1);
  }
  console.log(
    `contracts: ${result.ipc.registeredCount} Rust commands, ${result.ipc.checkedCalls} invoke sites, ` +
      `${result.caps.capabilityFiles} capability manifests, ${result.probes.probeFiles} probes, ` +
      `${result.docs.checkedLinks} doc links across ${result.docs.docFiles} docs — all agree`,
  );
}
