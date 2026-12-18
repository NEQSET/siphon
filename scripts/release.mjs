// Used by the release workflow (.github/workflows/release.yml):
//
//   node scripts/release.mjs v0.3.0
//
// It checks that the tag and the version numbers in the project agree, then
// prints the section of CHANGELOG.md for that version. Those lines become
// the text of the GitHub release, and the "what's new" that Siphon shows
// when it offers the update. Without them, or with numbers that disagree,
// it stops, so a half-prepared release is never built.

import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

/** "v0.3.0" -> "0.3.0"; null when the tag is not a version tag. */
export function versionOfTag(tag) {
  const match = /^v(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)$/.exec(String(tag ?? "").trim());
  return match ? match[1] : null;
}

/**
 * The lines under "## <version>" in the changelog, up to the next "## "
 * heading. The heading may also read "## v0.3.0", "## [0.3.0]" or
 * "## 0.3.0 - 2026-12-19". Null when the section is missing or empty.
 */
export function notesFor(changelog, version) {
  const lines = String(changelog).split(/\r?\n/);
  const isHeading = (line) => /^##\s/.test(line);
  const names = (line) => {
    const match = /^##\s+\[?v?([0-9][^\]\s]*)\]?(?:\s.*)?$/.exec(line.trim());
    return match !== null && match[1] === version;
  };
  const start = lines.findIndex((line) => isHeading(line) && names(line));
  if (start === -1) return null;
  const rest = lines.slice(start + 1);
  const end = rest.findIndex(isHeading);
  const notes = (end === -1 ? rest : rest.slice(0, end)).join("\n").trim();
  return notes === "" ? null : notes;
}

/** The version in the [package] part of a Cargo.toml. */
export function cargoVersion(cargoToml) {
  const text = String(cargoToml);
  const start = text.search(/^\[package\]\s*$/m);
  if (start === -1) return null;
  const rest = text.slice(start).split(/\r?\n/).slice(1);
  for (const line of rest) {
    if (/^\[/.test(line)) break;
    const match = /^version\s*=\s*"([^"]+)"/.exec(line);
    if (match) return match[1];
  }
  return null;
}

/** Everything that keeps this tag from being released; empty when it may go ahead. */
export function problems(tag, versions, changelog) {
  const version = versionOfTag(tag);
  if (version === null) return [`"${tag}" is not a version tag. It should look like v0.3.0.`];
  const found = [];
  for (const [file, number] of Object.entries(versions)) {
    if (number !== version) found.push(`${file} says ${number ?? "nothing"}, the tag says ${version}.`);
  }
  if (notesFor(changelog, version) === null) {
    found.push(`CHANGELOG.md has no lines under "## ${version}".`);
  }
  return found;
}

function main() {
  const tag = process.argv[2];
  const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
  const versions = {
    "package.json": JSON.parse(read("package.json")).version,
    "src-tauri/tauri.conf.json": JSON.parse(read("src-tauri/tauri.conf.json")).version,
    "src-tauri/Cargo.toml": cargoVersion(read("src-tauri/Cargo.toml")),
  };
  const changelog = read("CHANGELOG.md");
  const found = problems(tag, versions, changelog);
  if (found.length > 0) {
    for (const problem of found) console.error(problem);
    process.exit(1);
  }
  console.log(notesFor(changelog, versionOfTag(tag)));
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
