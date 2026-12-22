import assert from "node:assert/strict";
import { test } from "node:test";
import type { AppUpdate } from "../src/api.ts";
import {
  NOTES_MAX_LENGTH,
  NOTES_MAX_LINES,
  notesLines,
  updateBlocker,
  updateQuestion,
  updateTitle,
  versionNote,
} from "../src/update.ts";

const UPDATE: AppUpdate = { version: "0.3.1", currentVersion: "0.3.0", notes: null };

test("no notes give no lines", () => {
  assert.deepEqual(notesLines(null), { lines: [], more: false });
  assert.deepEqual(notesLines(undefined), { lines: [], more: false });
  assert.deepEqual(notesLines("  \n\r\n  "), { lines: [], more: false });
});

test("markdown signs are dropped and the words are kept", () => {
  const notes = [
    "## What's new",
    "",
    "- Faster **channel** lists",
    "* Fixed `resume all`",
    "+ See [the README](https://example.com/readme) for more",
    "1. First",
    "2) Second",
  ].join("\r\n");
  assert.deepEqual(notesLines(notes).lines.slice(0, 6), [
    "What's new",
    "Faster channel lists",
    "Fixed resume all",
    "See the README for more",
    "First",
    "Second",
  ]);
});

test("notes are never read as markup: tags stay plain text", () => {
  const { lines } = notesLines("<img src=x onerror=alert(1)> <b>bold</b>");
  assert.deepEqual(lines, ["<img src=x onerror=alert(1)> <b>bold</b>"]);
});

test("only the first lines are shown, and the rest is announced", () => {
  const many = Array.from({ length: NOTES_MAX_LINES + 3 }, (_, i) => `- change ${i + 1}`).join("\n");
  const { lines, more } = notesLines(many);
  assert.equal(lines.length, NOTES_MAX_LINES);
  assert.equal(lines[0], "change 1");
  assert.equal(more, true);
  const exact = Array.from({ length: NOTES_MAX_LINES }, (_, i) => `- change ${i + 1}`).join("\n");
  assert.equal(notesLines(exact).more, false);
});

test("a very long line is cut with an ellipsis", () => {
  const [line] = notesLines(`- ${"word ".repeat(100)}`).lines;
  assert.equal(line.length <= NOTES_MAX_LENGTH, true);
  assert.equal(line.endsWith("…"), true);
});

test("a hyphen or star inside a line is not a bullet", () => {
  assert.deepEqual(notesLines("MP4 - now with cover art * really").lines, ["MP4 - now with cover art * really"]);
});

test("the update waits for running downloads, not for waiting ones", () => {
  assert.equal(updateBlocker(0), null);
  assert.equal(updateBlocker(-1), null);
  assert.match(updateBlocker(1) ?? "", /^1 download is still running\./);
  assert.match(updateBlocker(3) ?? "", /^3 downloads are still running\./);
});

test("the question names the new version", () => {
  const text = updateQuestion(UPDATE);
  assert.match(text, /^Siphon 0\.3\.1 is ready\./);
  assert.match(text, /list is kept/);
  // The copy from the ZIP file does not install anything.
  assert.match(updateQuestion(UPDATE, true), /new ZIP/);
  assert.equal(updateTitle(UPDATE), "Update to Siphon 0.3.1");
});

test("the settings line says what is known about new versions", () => {
  assert.equal(versionNote("0.3.0", "idle"), "Siphon 0.3.0");
  assert.equal(versionNote("0.3.0", "checking"), "Siphon 0.3.0 · checking…");
  assert.equal(versionNote("0.3.0", "current"), "Siphon 0.3.0 · up to date");
  assert.equal(versionNote("0.3.0", UPDATE), "Siphon 0.3.0 · 0.3.1 is available");
  assert.equal(versionNote("0.3.0", { failed: "no connection" }), "Siphon 0.3.0 · could not check: no connection");
});
