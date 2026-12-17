#!/usr/bin/env node
/**
 * One-command local release helper for Floaty.
 *
 * Usage:
 *   npm run release -- patch             # 0.3.3 -> 0.3.4
 *   npm run release -- minor             # 0.3.3 -> 0.4.0
 *   npm run release -- major             # 0.3.3 -> 1.0.0
 *   npm run release -- 0.4.0             # explicit version (or 0.4.0-rc.1)
 *   npm run release -- minor --dry-run   # preview without changing any files
 *
 * Options:
 *   --dry-run                Preview the version, changelog roll, commit, and tag without writing
 *   --allow-empty-changelog  Allow releasing even if ## Unreleased has no entries
 *   --allow-branch           Allow cutting a release from a branch other than main
 *   --skip-lint              Skip `npm run lint` before committing (not recommended)
 *   -h, --help               Show this help
 *
 * Never pushes automatically — prints `git push origin main --tags` at the end.
 */

import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const DEFAULT_ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const SEMVER_RE = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+([0-9A-Za-z.-]+))?$/;
const VERSION_FILES = [
  "package.json",
  "package-lock.json",
  "src-tauri/tauri.conf.json",
  "src-tauri/Cargo.toml",
  "src-tauri/Cargo.lock",
];

/** Parse core numeric triple and optional SemVer 2.0 prerelease identifiers. */
export function parseSemver(v) {
  const m = SEMVER_RE.exec(String(v).trim().replace(/^v/, ""));
  if (!m) return null;
  return {
    major: Number(m[1]),
    minor: Number(m[2]),
    patch: Number(m[3]),
    pre: m[4] ? m[4].split(".") : [],
    raw: `${m[1]}.${m[2]}.${m[3]}${m[4] ? `-${m[4]}` : ""}${m[5] ? `+${m[5]}` : ""}`,
  };
}

/** SemVer 2.0 precedence comparison: -1 if a < b, 0 if equal, 1 if a > b. */
export function compareSemver(a, b) {
  const va = parseSemver(a);
  const vb = parseSemver(b);
  if (!va || !vb) throw new Error(`invalid semver comparison: "${a}" vs "${b}"`);
  for (const field of ["major", "minor", "patch"]) {
    if (va[field] !== vb[field]) return va[field] < vb[field] ? -1 : 1;
  }
  if (va.pre.length === 0 && vb.pre.length === 0) return 0;
  if (va.pre.length === 0) return 1;
  if (vb.pre.length === 0) return -1;
  const len = Math.max(va.pre.length, vb.pre.length);
  for (let i = 0; i < len; i += 1) {
    const x = va.pre[i];
    const y = vb.pre[i];
    if (x === undefined) return -1;
    if (y === undefined) return 1;
    if (x === y) continue;
    const xNum = /^\d+$/.test(x);
    const yNum = /^\d+$/.test(y);
    if (xNum && yNum) return Number(x) < Number(y) ? -1 : 1;
    if (xNum) return -1;
    if (yNum) return 1;
    return x < y ? -1 : 1;
  }
  return 0;
}

/**
 * Compute the next version from `current` and a bump keyword (`patch`, `minor`, `major`)
 * or explicit SemVer string (`0.4.0`, `v0.4.0`, `0.4.0-rc.1`).
 */
export function resolveNextVersion(current, bumpArg) {
  const cur = parseSemver(current);
  if (!cur) throw new Error(`current version "${current}" is not valid semver`);
  const arg = String(bumpArg ?? "").trim();
  if (!arg) {
    throw new Error("missing bump argument (expected patch, minor, major, or X.Y.Z)");
  }

  let next;
  if (arg === "patch") {
    next =
      cur.pre.length > 0
        ? `${cur.major}.${cur.minor}.${cur.patch}`
        : `${cur.major}.${cur.minor}.${cur.patch + 1}`;
  } else if (arg === "minor") {
    next = `${cur.major}.${cur.minor + 1}.0`;
  } else if (arg === "major") {
    next = `${cur.major + 1}.0.0`;
  } else {
    const parsed = parseSemver(arg);
    if (!parsed) {
      throw new Error(`"${arg}" is not a valid bump (expected patch, minor, major, or X.Y.Z)`);
    }
    next = parsed.raw;
  }

  if (compareSemver(next, cur.raw) <= 0) {
    throw new Error(`next version ${next} must be greater than current version ${cur.raw}`);
  }
  return next;
}

/**
 * Roll `## Unreleased` in CHANGELOG.md into `## <version> - <date>`, leaving a fresh
 * `## Unreleased` heading above it. Preserves LF/CRLF endings.
 */
export function rollChangelog(text, version, date, { allowEmpty = false } = {}) {
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  const normalized = text.replace(/\r\n/g, "\n");
  const headerRe = /^## Unreleased[ \t]*$/m;
  const headerMatch = headerRe.exec(normalized);
  if (!headerMatch) {
    throw new Error('CHANGELOG.md has no "## Unreleased" heading');
  }
  const afterHeader = headerMatch.index + headerMatch[0].length;
  const rest = normalized.slice(afterHeader);
  const nextHeading = rest.search(/\n## /);
  const body = (nextHeading === -1 ? rest : rest.slice(0, nextHeading)).trim();
  if (!body && !allowEmpty) {
    throw new Error(
      'CHANGELOG.md "## Unreleased" is empty — add release notes or pass --allow-empty-changelog',
    );
  }
  const tail = nextHeading === -1 ? "\n" : `\n${rest.slice(nextHeading)}`;
  const rolledBody = body ? `\n\n${body}` : "";
  const updated =
    normalized.slice(0, headerMatch.index) +
    `## Unreleased\n\n## ${version} - ${date}${rolledBody}` +
    tail;
  return {
    text: updated.replace(/\n/g, eol),
    entriesCount: body ? body.split("\n").filter((l) => /^\s*-\s+/.test(l)).length : 0,
  };
}

function todayIso() {
  const d = new Date();
  const yyyy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  return `${yyyy}-${mm}-${dd}`;
}

function git(args, cwd, { allowFail = false } = {}) {
  try {
    return execFileSync("git", args, {
      cwd,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
  } catch (err) {
    if (allowFail) return null;
    throw new Error(`git ${args.join(" ")} failed: ${err.stderr?.trim() || err.message}`);
  }
}

function runNpm(args, cwd) {
  const cmd = process.platform === "win32" ? "npm.cmd" : "npm";
  execFileSync(cmd, args, { cwd, stdio: "inherit", shell: process.platform === "win32" });
}

function parseCliArgs(argv) {
  const opts = {
    bump: "",
    dryRun: false,
    allowEmptyChangelog: false,
    allowBranch: false,
    skipLint: false,
    help: false,
  };
  for (const arg of argv) {
    if (arg === "--dry-run") opts.dryRun = true;
    else if (arg === "--allow-empty-changelog") opts.allowEmptyChangelog = true;
    else if (arg === "--allow-branch") opts.allowBranch = true;
    else if (arg === "--skip-lint") opts.skipLint = true;
    else if (arg === "-h" || arg === "--help") opts.help = true;
    else if (arg.startsWith("-")) throw new Error(`unknown option "${arg}" (try --help)`);
    else if (!opts.bump) opts.bump = arg;
    else throw new Error(`unexpected argument "${arg}"`);
  }
  return opts;
}

function main() {
  const opts = parseCliArgs(process.argv.slice(2));
  if (opts.help || !opts.bump) {
    console.log(
      readFileSync(new URL(import.meta.url), "utf8")
        .split("*/")[0]
        .replace(/^#![^\n]*\n/, ""),
    );
    process.exit(opts.help ? 0 : 1);
  }

  const root = DEFAULT_ROOT;
  const current = JSON.parse(readFileSync(join(root, "package.json"), "utf8")).version;
  const next = resolveNextVersion(current, opts.bump);
  const tag = `v${next}`;
  const isPrerelease = next.includes("-");
  const date = todayIso();

  const branch = git(["branch", "--show-current"], root);
  if (branch !== "main" && !opts.allowBranch) {
    const msg = `current branch is "${branch}" (expected "main"; pass --allow-branch to override)`;
    if (opts.dryRun) console.log(`  warn  ${msg}`);
    else throw new Error(msg);
  }

  const dirty = git(["status", "--porcelain"], root);
  if (dirty) {
    const msg = "working tree is not clean — commit or stash changes before releasing";
    if (opts.dryRun) console.log(`  warn  ${msg}`);
    else throw new Error(msg);
  }

  const existingTag = git(["rev-parse", "--verify", "--quiet", `refs/tags/${tag}`], root, {
    allowFail: true,
  });
  if (existingTag) {
    throw new Error(`tag ${tag} already exists (${existingTag.slice(0, 9)})`);
  }

  const changelogPath = join(root, "CHANGELOG.md");
  let rolled = null;
  if (!isPrerelease) {
    const changelogRaw = readFileSync(changelogPath, "utf8");
    rolled = rollChangelog(changelogRaw, next, date, { allowEmpty: opts.allowEmptyChangelog });
  }

  const commitFiles = rolled ? [...VERSION_FILES, "CHANGELOG.md"] : [...VERSION_FILES];
  const commitMsg = `chore(release): ${tag}`;

  if (opts.dryRun) {
    console.log(`release (dry run): ${current} -> ${next} (${tag})`);
    console.log(`  branch     ${branch}`);
    console.log(`  files      ${commitFiles.join(", ")}`);
    console.log(
      `  changelog  ${
        rolled
          ? `roll ## Unreleased (${rolled.entriesCount} bullet(s)) into ## ${next} - ${date}`
          : "unchanged (prerelease tag)"
      }`,
    );
    console.log(`  commit     ${commitMsg}`);
    console.log(`  tag        ${tag} (annotated)`);
    console.log(`  next step  git push origin ${branch} --tags`);
    return;
  }

  execFileSync(process.execPath, [join(root, "scripts", "set-version.mjs"), next], {
    cwd: root,
    stdio: "inherit",
  });

  if (rolled) {
    writeFileSync(changelogPath, rolled.text);
    console.log(
      `release: rolled CHANGELOG.md ## Unreleased (${rolled.entriesCount} bullet(s)) -> ## ${next} - ${date}`,
    );
  }

  if (!opts.skipLint) {
    runNpm(["run", "lint"], root);
  }

  execFileSync("git", ["add", "--", ...commitFiles], { cwd: root, stdio: "inherit" });
  execFileSync("git", ["commit", "-m", commitMsg], { cwd: root, stdio: "inherit" });
  execFileSync("git", ["tag", "-a", tag, "-m", `Release ${tag}`], { cwd: root, stdio: "inherit" });

  console.log(`\nrelease: created commit and tag ${tag} (${current} -> ${next})`);
  console.log(`  review:  git show --stat ${tag}`);
  console.log(`  publish: git push origin ${branch} --tags`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (err) {
    console.error(`release: ${err.message}`);
    process.exit(1);
  }
}
