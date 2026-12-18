import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
// @ts-expect-error: a plain JavaScript file, used as it is by the release workflow
import { cargoVersion, notesFor, problems, versionOfTag } from "../scripts/release.mjs";

const CHANGELOG = [
  "# Changelog",
  "",
  "Some words about the file.",
  "",
  "## 0.3.1",
  "",
  "- Fixed the thing",
  "- Faster lists",
  "",
  "## [0.3.0] - 2026-12-19",
  "",
  "- First public release",
  "",
  "## v0.2.9",
  "",
  "## 0.2.8",
  "- Older",
].join("\r\n");

const AGREE = { "package.json": "0.3.1", "tauri.conf.json": "0.3.1", "Cargo.toml": "0.3.1" };

test("a version tag is a v and three numbers", () => {
  assert.equal(versionOfTag("v0.3.0"), "0.3.0");
  assert.equal(versionOfTag("v1.20.3-beta.1"), "1.20.3-beta.1");
  assert.equal(versionOfTag("0.3.0"), null);
  assert.equal(versionOfTag("v0.3"), null);
  assert.equal(versionOfTag("backup-2026-12-04"), null);
  assert.equal(versionOfTag(undefined), null);
});

test("the notes are the lines under the version's heading", () => {
  assert.equal(notesFor(CHANGELOG, "0.3.1"), "- Fixed the thing\n- Faster lists");
  assert.equal(notesFor(CHANGELOG, "0.3.0"), "- First public release");
  assert.equal(notesFor(CHANGELOG, "0.2.8"), "- Older");
});

test("a missing or empty section gives no notes", () => {
  assert.equal(notesFor(CHANGELOG, "0.2.9"), null);
  assert.equal(notesFor(CHANGELOG, "9.9.9"), null);
  // "0.3" must not match "0.3.1".
  assert.equal(notesFor(CHANGELOG, "0.3"), null);
});

test("the version is read from the package part of Cargo.toml only", () => {
  const toml = '[dependencies]\nversion = "9.9.9"\n\n[package]\nname = "siphon"\nversion = "0.3.1"\n\n[lib]\nversion = "1"\n';
  assert.equal(cargoVersion(toml), "0.3.1");
  assert.equal(cargoVersion('[package]\nname = "x"\n[lib]\nversion = "1"\n'), null);
  assert.equal(cargoVersion("nothing here"), null);
});

test("a release goes ahead only when everything agrees", () => {
  assert.deepEqual(problems("v0.3.1", AGREE, CHANGELOG), []);
  assert.equal(problems("release-1", AGREE, CHANGELOG).length, 1);
  const stale = problems("v0.3.1", { ...AGREE, "Cargo.toml": "0.3.0" }, CHANGELOG);
  assert.deepEqual(stale, ["Cargo.toml says 0.3.0, the tag says 0.3.1."]);
  const noNotes = problems("v0.2.9", { "package.json": "0.2.9" }, CHANGELOG);
  assert.deepEqual(noNotes, ['CHANGELOG.md has no lines under "## 0.2.9".']);
});

test("the project as it stands could be released under its own version", () => {
  const read = (path: string) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
  const version = JSON.parse(read("package.json")).version;
  const versions = {
    "package.json": version,
    "src-tauri/tauri.conf.json": JSON.parse(read("src-tauri/tauri.conf.json")).version,
    "src-tauri/Cargo.toml": cargoVersion(read("src-tauri/Cargo.toml")),
  };
  assert.deepEqual(problems(`v${version}`, versions, read("CHANGELOG.md")), []);
});
