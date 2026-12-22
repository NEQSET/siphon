// Typed wrappers around the backend commands defined in src-tauri/src.

import { invoke } from "@tauri-apps/api/core";

export type VideoFormat = "mp4" | "mkv" | "webm";
export type AudioFormat = "mp3" | "m4a";

export interface Settings {
  downloadDir: string;
  /** A resolution such as "1080", or "mp3" for audio. */
  defaultQuality: string;
  defaultFormat: VideoFormat;
  cookiesBrowser: string;
  /**
   * What a stats file holds: the boxes as they were last left in the "save stats"
   * question, kept at every change, also when no file is saved then. Never empty.
   */
  statsFields: StatsField[];
}

export interface QualityOption {
  quality: string;
  label: string;
  detail: string;
  approxBytes: number | null;
}

export type ChannelTab = "videos" | "shorts" | "live";

/** A pasted link that is a YouTube channel rather than a video. */
export interface ChannelRef {
  kind: "channel";
  /** The channel's address without any tab, e.g. https://www.youtube.com/@name */
  url: string;
  /** The tab the pasted link pointed at. */
  tab: ChannelTab;
}

export interface ChannelVideo {
  id: string;
  url: string;
  title: string;
  /** Seconds. Not known for Shorts, nor for anything live or not started. */
  duration: number | null;
  /** Rounded by YouTube; sometimes missing. */
  views: number | null;
  /** "3 weeks ago". Videos and live only; null when unknown. */
  age: string | null;
  thumbnail: string;
  /** Why it cannot be downloaded yet ("live now", "not started yet"); null otherwise. */
  blocked: string | null;
  /** Only channel members can watch it. */
  membersOnly: boolean;
}

export interface ChannelPage {
  /** The channel's name ("" when unknown). */
  channel: string;
  entries: ChannelVideo[];
  /** Position to ask for next; null when there is nothing more. */
  nextStart: number | null;
  /** The channel has no such tab at all. */
  tabMissing: boolean;
  /** How many entries a full page holds (50). */
  pageSize: number;
}

/** A video's public numbers, as read just before it was downloaded. */
export interface VideoStats {
  /** Identifies the video: "<site>:<id>", or the link when the site gives no proper id. */
  key: string;
  title: string;
  url: string;
  /** "YouTube", "YouTube Short", "Instagram", "X", … ("" when unknown). */
  site: string;
  channel: string | null;
  /** "2026-11-17" */
  uploaded: string | null;
  views: number | null;
  likes: number | null;
  comments: number | null;
  /** YouTube only gives a rounded comment count from 1,000 up. */
  commentsRounded: boolean;
  description: string | null;
  /** When the numbers were read (Unix seconds); 0 when unknown. */
  fetchedAt: number;
}

/** One line of a stats file: a video and the files downloaded from it. */
export interface StatsRow extends VideoStats {
  files: string[];
}

export type StatsFormat = "txt" | "csv";

/** One thing a stats file can say about a video; the user ticks the ones they want. */
export type StatsField =
  | "title"
  | "views"
  | "likes"
  | "comments"
  | "description"
  | "link"
  | "uploaded"
  | "channel"
  | "site"
  | "files"
  /** When the numbers were read. */
  | "asOf";

export interface SavedStats {
  folder: string;
  /** Full paths of the files that were written. */
  files: string[];
  /** Rows the backend could not use. */
  skipped: number;
}

export interface VideoInfo {
  kind: "video";
  url: string;
  title: string;
  uploader: string | null;
  duration: number | null;
  /** The resolutions available in each file format, without re-encoding. */
  video: Record<VideoFormat, QualityOption[]>;
  /** Estimated audio sizes. */
  audio: Record<AudioFormat, number | null>;
  hasAudio: boolean;
  hasThumbnail: boolean;
  stats: VideoStats;
}

export interface PlaylistInfo {
  kind: "playlist";
  title: string;
  entries: { url: string; title: string | null }[];
  /** Set only for an Instagram post with several videos: the post's own numbers. */
  stats: VideoStats | null;
}

export type Analysis = VideoInfo | PlaylistInfo | ChannelRef;

export type DownloadEvent =
  | {
      type: "progress";
      id: string;
      stage: string;
      downloaded: number | null;
      total: number | null;
      speed: number | null;
      eta: number | null;
    }
  | { type: "stage"; id: string; stage: string }
  | {
      type: "finished";
      id: string;
      ok: boolean;
      cancelled: boolean;
      path: string | null;
      bytes: number | null;
      error: string | null;
    };

export interface SetupEvent {
  message: string;
  percent: number | null;
}

export interface ToolsInfo {
  ytdlp: string;
  ffmpeg: string;
  deno: string;
  /** What an update check changed, or why it could not finish. */
  notes: string[];
}

/** A newer version of Siphon itself, found on its releases page. */
export interface AppUpdate {
  version: string;
  currentVersion: string;
  /** The release notes as written on GitHub (Markdown); null when there are none. */
  notes: string | null;
}

/** What the backend reports while a new version is fetched and installed. */
export type AppUpdateEvent =
  | { type: "progress"; downloaded: number; total: number | null }
  | { type: "installing" };

export interface DownloadRequest {
  id: string;
  url: string;
  /** A resolution, "best", "audio" or "thumbnail". */
  quality: string;
  /** The file format: mp4/mkv/webm, mp3/m4a, or jpg. */
  format: string;
  /** Embed the thumbnail as the video file's cover. */
  cover: boolean;
  approxBytes: number | null;
}

export const QUALITIES = ["360", "480", "720", "1080", "1440", "2160", "4320", "mp3"];
export const VIDEO_FORMATS: VideoFormat[] = ["mp4", "mkv", "webm"];
export const AUDIO_FORMATS: AudioFormat[] = ["mp3", "m4a"];
export const BROWSERS = ["off", "firefox", "chrome", "edge", "brave", "opera", "vivaldi", "chromium"];

export const api = {
  /** Whether yt-dlp, ffmpeg and Deno are all there already. */
  toolsPresent: () => invoke<boolean>("tools_present"),
  initTools: () => invoke<ToolsInfo>("init_tools"),
  checkUpdates: () => invoke<ToolsInfo>("check_updates"),
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  /** `lookup` is an id of the caller's choosing, for `cancelLookup`. */
  analyze: (lookup: string, url: string, playlist = false) => invoke<Analysis>("analyze", { lookup, url, playlist }),
  /** Stop a lookup; it then fails with "Stopped". Does nothing when it is over. */
  cancelLookup: (id: string) => invoke<void>("cancel_lookup", { id }),
  startDownload: (request: DownloadRequest) =>
    invoke<{ diskChecked: boolean }>("start_download", { ...request }),
  cancelDownload: (id: string) => invoke<void>("cancel_download", { id }),
  /** Delete the partial data of downloads that were taken off the list. */
  discardPartials: (downloads: Pick<DownloadRequest, "url" | "quality" | "format" | "cover">[]) =>
    invoke<void>("discard_partials", { downloads }),
  loadQueue: () => invoke<unknown>("load_queue"),
  saveQueue: (queue: unknown) => invoke<void>("save_queue", { queue }),
  openDownloadFolder: () => invoke<void>("open_download_folder"),
  listChannel: (lookup: string, url: string, tab: ChannelTab, start: number) =>
    invoke<ChannelPage>("list_channel", { lookup, url, tab, start }),
  saveStats: (rows: StatsRow[], formats: StatsFormat[], fields: StatsField[]) =>
    invoke<SavedStats>("save_stats", { rows, formats, fields }),
  loadFinished: () => invoke<unknown>("load_finished"),
  saveFinished: (rows: unknown) => invoke<void>("save_finished", { rows }),
  appVersion: () => invoke<string>("app_version"),
  /** Ask the releases page for a newer Siphon; null when this one is the newest. */
  checkAppUpdate: () => invoke<AppUpdate | null>("check_app_update"),
  /** Fetch and install the version found by the last check. Siphon closes when it works. */
  installAppUpdate: () => invoke<void>("install_app_update"),
  /** Whether this copy was installed and so has an uninstaller. */
  canUninstall: () => invoke<boolean>("can_uninstall"),
  /** True for the copy from the ZIP file, which is replaced by hand. */
  isPortable: () => invoke<boolean>("is_portable"),
  /** True when it was opened inside the ZIP file, without unpacking that first. */
  openedFromZip: () => invoke<boolean>("opened_from_zip"),
  openReleasesPage: () => invoke<void>("open_releases_page"),
  /** Open the uninstaller. Siphon closes when it works. */
  uninstallApp: () => invoke<void>("uninstall_app"),
};
