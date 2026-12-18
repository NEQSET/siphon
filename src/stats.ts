// Turning the finished downloads in the list into the lines of a stats file,
// and the things such a file can hold.

import type { StatsField, StatsRow, VideoStats } from "./api";

/** A tick box of the "save stats" question. */
export interface StatsChoice {
  field: StatsField;
  /** The word next to the box. */
  label: string;
  /** Shown when the mouse rests on it. */
  hint: string;
}

/**
 * Everything a stats file can hold about a video, in the order of the tick
 * boxes. The backend knows the same names in the same order (`Field` in
 * src-tauri/src/stats.rs); one of its tests reads this list to make sure.
 */
export const STATS_FIELDS: StatsChoice[] = [
  { field: "title", label: "title", hint: "The video's title. Instagram has no titles, so the first line of the caption" },
  { field: "views", label: "views", hint: "How often it was watched. Instagram does not give this" },
  { field: "likes", label: "likes", hint: "The number of likes" },
  { field: "comments", label: "comments", hint: "The number of comments. YouTube rounds it from 1,000 up" },
  { field: "description", label: "description", hint: "The description or caption, in full" },
  { field: "link", label: "link", hint: "The video's address" },
  { field: "uploaded", label: "upload date", hint: "The day the video was uploaded" },
  { field: "channel", label: "channel", hint: "The channel or account it comes from" },
  { field: "site", label: "site", hint: "YouTube, YouTube Short, Instagram and so on" },
  { field: "files", label: "file names", hint: "The names of the files you downloaded" },
  { field: "asOf", label: "time read", hint: "When Siphon read the numbers: just before the download" },
];

/** What the stats file needs to know about one finished download. */
export interface FinishedJob {
  title: string;
  url: string;
  /** Where the file ended up, when the backend reported it. */
  path: string | null;
  stats: VideoStats | null;
}

/** The last part of a path, whichever way its slashes lean. */
export function fileName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

/**
 * Shape check for stats read back from a saved list. The file may have been
 * written by another version or edited by hand, and one malformed object
 * must not spoil a whole stats file.
 */
export function isVideoStats(value: unknown): value is VideoStats {
  if (typeof value !== "object" || value === null) return false;
  const v = value as Record<string, unknown>;
  const text = (x: unknown) => typeof x === "string";
  const textOrNull = (x: unknown) => x === null || typeof x === "string";
  // Whole and not negative, as the backend counts: it turns a row with any other number away.
  const count = (x: unknown) => typeof x === "number" && Number.isSafeInteger(x) && x >= 0;
  const countOrNull = (x: unknown) => x === null || count(x);
  return (
    text(v.key) &&
    text(v.title) &&
    text(v.url) &&
    text(v.site) &&
    textOrNull(v.channel) &&
    textOrNull(v.uploaded) &&
    countOrNull(v.views) &&
    countOrNull(v.likes) &&
    countOrNull(v.comments) &&
    typeof v.commentsRounded === "boolean" &&
    textOrNull(v.description) &&
    count(v.fetchedAt)
  );
}

/** A copy with the known fields only, so nothing else that sits on a saved object travels along. */
function plain(stats: VideoStats): VideoStats {
  const { key, title, url, site, channel, uploaded, views, likes, comments, commentsRounded, description, fetchedAt } =
    stats;
  return { key, title, url, site, channel, uploaded, views, likes, comments, commentsRounded, description, fetchedAt };
}

/** For a download whose numbers were never read: what the list itself knows about it. */
function withoutNumbers(job: FinishedJob): VideoStats {
  return {
    key: `job:${job.url}`,
    title: job.title,
    url: job.url,
    site: "",
    channel: null,
    uploaded: null,
    views: null,
    likes: null,
    comments: null,
    commentsRounded: false,
    description: null,
    fetchedAt: 0,
  };
}

/**
 * One line per video, in the order the videos first appear in the list. A
 * video downloaded more than once (say as MP4 and again as MP3) still gets
 * one line, with all its files and the most recently read numbers. Every
 * finished download ends up in a line, with or without numbers.
 */
export function statsRows(jobs: FinishedJob[]): StatsRow[] {
  const byVideo = new Map<string, StatsRow>();
  for (const job of jobs) {
    const stats = job.stats ?? withoutNumbers(job);
    const file = job.path ? fileName(job.path) : "";
    const row = byVideo.get(stats.key);
    if (!row) {
      byVideo.set(stats.key, { ...plain(stats), files: file ? [file] : [] });
      continue;
    }
    if (stats.fetchedAt > row.fetchedAt) Object.assign(row, plain(stats));
    if (file && !row.files.includes(file)) row.files.push(file);
  }
  return [...byVideo.values()];
}
