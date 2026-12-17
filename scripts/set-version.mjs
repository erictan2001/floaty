// Set the app version everywhere it is written down.
//
// A release is a tag, and the tag is the only place the version should have to be
// typed: tauri.conf.json names the installers and shows in the exe's properties,
// Cargo.toml names the binary, package.json keeps the node tooling honest. When
// those disagree with the tag, the release page says one version and the file it
// hands you says another.
//
//   node scripts/set-version.mjs 0.2.0
//
// The release workflow runs this with the version from the pushed tag.

import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");

const version = (process.argv[2] ?? "").trim();
if (!/^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/.test(version)) {
  console.error(`set-version: "${version}" is not a version (expected e.g. 0.2.0)`);
  process.exit(1);
}

const edited = [];

function writeJsonPreservingEol(fullPath, rawText, json) {
  const eol = rawText.includes("\r\n") ? "\r\n" : "\n";
  const serialized = `${JSON.stringify(json, null, 2)}\n`.replace(/\n/g, eol);
  writeFileSync(fullPath, serialized);
}

for (const file of ["package.json", "src-tauri/tauri.conf.json"]) {
  const full = join(root, file);
  const raw = readFileSync(full, "utf8");
  const json = JSON.parse(raw);
  if (json.version === version) continue;
  json.version = version;
  writeJsonPreservingEol(full, raw, json);
  edited.push(file);
}

// Only the package's own version: the first one, which is above every [section]
// (a dependency's version line lives inside a section and is indented).
const cargoFile = "src-tauri/Cargo.toml";
const cargoPath = join(root, cargoFile);
const cargo = readFileSync(cargoPath, "utf8");
const next = cargo.replace(/^version = ".*"(\r?)$/m, `version = "${version}"$1`);
if (next !== cargo) {
  writeFileSync(cargoPath, next);
  edited.push(cargoFile);
}

const lockJsonFile = "package-lock.json";
const lockJsonPath = join(root, lockJsonFile);
const lockJsonRaw = readFileSync(lockJsonPath, "utf8");
const lockJson = JSON.parse(lockJsonRaw);
let lockJsonChanged = false;
if (lockJson.version !== version) {
  lockJson.version = version;
  lockJsonChanged = true;
}
if (lockJson.packages?.[""] && lockJson.packages[""].version !== version) {
  lockJson.packages[""].version = version;
  lockJsonChanged = true;
}
if (lockJsonChanged) {
  writeJsonPreservingEol(lockJsonPath, lockJsonRaw, lockJson);
  edited.push(lockJsonFile);
}

const cargoLockFile = "src-tauri/Cargo.lock";
const cargoLockPath = join(root, cargoLockFile);
const cargoLock = readFileSync(cargoLockPath, "utf8");
const nextCargoLock = cargoLock.replace(
  /(^\[\[package\]\]\r?\nname = "floaty"\r?\nversion = ")[^"]+(")/m,
  `$1${version}$2`,
);
if (nextCargoLock !== cargoLock) {
  writeFileSync(cargoLockPath, nextCargoLock);
  edited.push(cargoLockFile);
}

console.log(
  edited.length
    ? `set-version: ${version} written to ${edited.join(", ")}`
    : `set-version: ${version} was already set`,
);
