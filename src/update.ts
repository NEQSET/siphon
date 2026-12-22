// A new version of Siphon itself: what the window says about it, and when it
// may be installed. Finding and installing it is the backend's work
// (src-tauri/src/update.rs).

import type { AppUpdate } from "./api";

/** How many lines of "what's new" the question shows at most. */
export const NOTES_MAX_LINES = 6;
/** No line of the notes is shown longer than this. */
export const NOTES_MAX_LENGTH = 140;

/** How long after start-up the first look for a new version happens. */
export const FIRST_CHECK_MS = 4000;
/** A window that stays open for days looks again this often. */
export const RECHECK_MS = 24 * 60 * 60 * 1000;

/**
 * The release notes as plain lines for the window. They are written in
 * Markdown on GitHub and come from the internet, so nothing of them is ever
 * treated as markup: headings and bullets lose their signs, links keep only
 * their words, and the caller shows each line as text.
 */
export function notesLines(notes: string | null | undefined): { lines: string[]; more: boolean } {
  const all = (notes ?? "")
    .split(/\r?\n/)
    .map(plainLine)
    .filter((line) => line !== "");
  const lines = all.slice(0, NOTES_MAX_LINES).map(shorten);
  return { lines, more: all.length > NOTES_MAX_LINES };
}

function plainLine(line: string): string {
  return (
    line
      .trim()
      // "## Heading", "- item", "* item", "+ item", "1. item"
      .replace(/^#{1,6}\s+/, "")
      .replace(/^[-*+]\s+/, "")
      .replace(/^\d+[.)]\s+/, "")
      // [words](address) and ![picture](address)
      .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
      // **bold**, __bold__, `code`
      .replace(/\*\*|__|`/g, "")
      .replace(/\s+/g, " ")
      .trim()
  );
}

function shorten(line: string): string {
  return line.length <= NOTES_MAX_LENGTH ? line : `${line.slice(0, NOTES_MAX_LENGTH - 1).trimEnd()}…`;
}

/**
 * Why the new version cannot be installed at this moment, or null when it
 * can. Installing closes Siphon, and a download that is running would be cut
 * off in the middle; downloads that are only waiting are kept with the list.
 */
export function updateBlocker(running: number): string | null {
  if (running <= 0) return null;
  return running === 1
    ? "1 download is still running. Finish or pause it first."
    : `${running} downloads are still running. Finish or pause them first.`;
}

/** The question behind the update button. */
export function updateQuestion(update: AppUpdate, portable = false): string {
  if (portable) {
    return `Siphon ${update.version} is out. Close Siphon, then put the Siphon.exe from the new ZIP in place of this one.`;
  }
  return `Siphon ${update.version} is ready. Siphon closes and opens again; your list is kept.`;
}

/** What the update button says when the mouse rests on it. */
export function updateTitle(update: AppUpdate): string {
  return `Update to Siphon ${update.version}`;
}

/** The line under "Siphon" in the settings. */
export function versionNote(current: string, state: "idle" | "checking" | "current" | AppUpdate | { failed: string }): string {
  const version = `Siphon ${current}`;
  if (state === "idle") return version;
  if (state === "checking") return `${version} · checking…`;
  if (state === "current") return `${version} · up to date`;
  if ("failed" in state) return `${version} · could not check: ${state.failed}`;
  // The button next to it says "Update…".
  return `${version} · ${state.version} is available`;
}
