// The window's behaviour: paste one link or many, pick a quality and format, watch the downloads.

import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api, AUDIO_FORMATS, BROWSERS, QUALITIES, VIDEO_FORMATS } from "./api";
import type {
  AppUpdate,
  AppUpdateEvent,
  AudioFormat,
  ChannelRef,
  ChannelTab,
  DownloadEvent,
  PlaylistInfo,
  QualityOption,
  Settings,
  SetupEvent,
  StatsField,
  StatsFormat,
  StatsRow,
  ToolsInfo,
  VideoFormat,
  VideoInfo,
  VideoStats,
} from "./api";
import { createChannelPicker } from "./channel";
import { isYouTubeAddress, plainError } from "./errors";
import { formatBytes, formatDuration, formatEta, formatSpeed, qualityLabel } from "./format";
import { createPacer, DEFAULT_PACE, isYouTubeRefusal, planStarts } from "./pace";
import type { PaceConfig } from "./pace";
import { fileName, isVideoStats, STATS_FIELDS, statsRows } from "./stats";
import {
  FIRST_CHECK_MS,
  notesLines,
  RECHECK_MS,
  updateBlocker,
  updateQuestion,
  updateTitle,
  versionNote,
} from "./update";
import { youtubeId } from "./youtube";

/** How many downloads may run at the same time; the rest wait in line. */
const MAX_ACTIVE = 3;

/** How often a download is restarted by itself after a temporary failure. */
const MAX_AUTO_RETRIES = 2;
/** Failures that usually go away on a second attempt (sites refusing or dropping a connection). */
const TEMPORARY_FAILURE = /HTTP Error (403|429|5\d\d)|timed out|timeout|connection|temporar/i;

/** While YouTube downloads are being held back: how often to look whether the next may start. */
const PACE_CHECK_MS = 5000;

type JobStatus = "queued" | "running" | "done" | "failed" | "stopped";

type View = "main" | "settings" | "channel";

interface Job {
  id: string;
  url: string;
  /**
   * The video's id when the link is a single YouTube video, else null. Big
   * batches of these are slowed down; other sites, playlists and channels
   * never are. It also tells that two differently written links are one video.
   */
  videoId: string | null;
  title: string;
  /** A resolution ("1080"), "best", "audio" or "thumbnail". */
  quality: string;
  /** The file format: mp4/mkv/webm, mp3/m4a, or jpg. */
  format: string;
  /** Embed the thumbnail as the video file's cover. */
  cover: boolean;
  approxBytes: number | null;
  /** False for links added in bulk until their title and size have been looked up. */
  resolved: boolean;
  status: JobStatus;
  /** What the running job is doing: starting, video, audio, download, merging... */
  stage: string;
  /** Increases each time the job is started, so a stopped attempt can be told apart. */
  attempt: number;
  /** True once yt-dlp is actually running for this attempt. */
  launched: boolean;
  /** Automatic restarts used up since the user last started this download. */
  autoRetries: number;
  /**
   * Something of this download has reached the disk. Saved with the list:
   * progress itself is not saved as it arrives, so after a restart this is
   * the only sign that a stopped row holds partial data.
   */
  started: boolean;
  percent: number | null;
  /** Bytes from steps that already finished (the video part, once audio starts). */
  earlierBytes: number;
  /** Size of the part being downloaded right now. */
  stageBytes: number;
  downloaded: number | null;
  total: number | null;
  speed: number | null;
  eta: number | null;
  path: string | null;
  error: string | null;
  note: string | null;
  /** The video's public numbers, as read when the link was looked up; null if they never were. */
  stats: VideoStats | null;
  /** True once this download has been written to a stats file. */
  statsSaved: boolean;
}

interface PromptAction {
  label: string;
  primary?: boolean;
  /** The prompt stays open after this button is pressed. */
  keep?: boolean;
  /** The button is greyed out while this says no. Asked again whenever the prompt is drawn. */
  enabled?: () => boolean;
  run: () => void;
}

interface Prompt {
  text: string;
  actions: PromptAction[];
  /** A note, not a question: it gives way as soon as anything else is asked. */
  passive?: boolean;
  /** Controls of the question's own, shown between its text and its buttons. */
  extra?: HTMLElement;
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const urlInput = $<HTMLTextAreaElement>("url");
const fetchButton = $<HTMLButtonElement>("btn-fetch");
const statusLine = $("status");
const promptBox = $("prompt");
const promptText = $("prompt-text");
const promptExtra = $("prompt-extra");
const promptButtons = $("prompt-buttons");
const card = $("card");
const cardTitle = $("card-title");
const cardMeta = $("card-meta");
const cardQualities = $("card-qualities");
const cardFormatRow = $("card-format-row");
const cardFormats = $("card-formats");
const coverLabel = $("cover-label");
const coverBox = $<HTMLInputElement>("chk-cover");
const cardDetail = $("card-detail");
const downloadButton = $<HTMLButtonElement>("btn-download");
const downloadsSection = $("downloads");
const summary = $("summary");
const statsButton = $<HTMLButtonElement>("btn-stats");
const resumeAllButton = $<HTMLButtonElement>("btn-resume-all");
const removeWaitingButton = $<HTMLButtonElement>("btn-remove-waiting");
const clearButton = $<HTMLButtonElement>("btn-clear");
const slowNote = $("slow-note");
const slowText = $("slow-text");
const tryNowButton = $<HTMLButtonElement>("btn-try-now");
const list = $("list");
const footStatus = $("foot-status");
const folderName = $("folder-name");
const viewMain = $("view-main");
const viewSettings = $("view-settings");
const viewChannel = $("view-channel");
const settingsButton = $("btn-settings");
const toolVersions = $("tool-versions");
const updateButton = $<HTMLButtonElement>("btn-update");
const appUpdateButton = $<HTMLButtonElement>("btn-app-update");
const appCheckButton = $<HTMLButtonElement>("btn-app-check");
const appVersionNote = $("app-version");

let settings: Settings;
let jobs: Job[] = [];
const rows = new Map<string, HTMLElement>();

/** The video currently shown in the card, and what has been picked for it. */
let current: VideoInfo | null = null;
const choice = {
  quality: "1080",
  videoFormat: "mp4" as VideoFormat,
  audioFormat: "mp3" as AudioFormat,
  cover: false,
};
/** Increases with every lookup so a slow, outdated answer can be ignored. */
let lookupToken = 0;

/** Questions waiting for an answer; only the first is shown. */
const prompts: Prompt[] = [];

/** Resolves once yt-dlp, ffmpeg and Deno are installed and up to date. */
let toolsReady: Promise<unknown>;

/** The view on screen, and the one the settings button goes back to. */
let shownView: View = "main";
let behindSettings: "main" | "channel" = "main";

/** How fast YouTube downloads may start, and the bucket that hands the starts out (see pace.ts). */
const pace = paceConfig();
const pacer = createPacer(pace, performance.now());
/** Ticks while YouTube downloads are being held back, so that they start once they may. */
let paceTimer: number | null = null;

/** True from the click on "save stats" until its question is answered and the file is written. */
let statsBusy = false;

/** This copy's version number, for the settings. */
let appVersion = "";
/** A newer Siphon that the last check found; null while this one is the newest known. */
let appUpdate: AppUpdate | null = null;
/** True while the releases page is being asked. */
let checkingApp = false;
/** True from "update now" until Siphon closes, or until the attempt fails. */
let updating = false;
/** The update question while it is in the box, and the line in it that says what it waits for. */
let updatePrompt: Prompt | null = null;
let updateWait: HTMLElement | null = null;

// ---------------------------------------------------------------- helpers

function setStatus(message: string, isError = false) {
  statusLine.textContent = message;
  statusLine.classList.toggle("error", isError);
}

function errorText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
}

/**
 * An error from a lookup or a download, in words for the screen (errors.ts).
 * Anything that decides by yt-dlp's own wording, like the slowing of YouTube
 * batches, must look at the error before it goes through here.
 */
function explain(message: string, youtube: boolean): string {
  return plainError(message, { youtube, cookiesBrowser: settings.cookiesBrowser });
}

function isLink(text: string): boolean {
  return /^https?:\/\/\S+$/i.test(text);
}

function folderLabel(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

function plural(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? "" : "s"}`;
}

function formatName(format: string): string {
  return format === "webm" ? "WebM" : format.toUpperCase();
}

/** "1080p MP4", "MP3", "thumbnail": what a download will produce. */
function outputLabel(quality: string, format: string): string {
  if (quality === "thumbnail") return "thumbnail";
  if (quality === "audio") return formatName(format);
  return `${qualityLabel(quality)} ${formatName(format)}`;
}

/** What links added in bulk are downloaded as, from the settings. */
function batchTarget(): { quality: string; format: string } {
  return settings.defaultQuality === "mp3"
    ? { quality: "audio", format: "mp3" }
    : { quality: settings.defaultQuality, format: settings.defaultFormat };
}

/** A time of day such as "15:45", that many milliseconds from now, rounded up to the minute. */
function clockTime(msFromNow: number): string {
  const minute = 60_000;
  const at = new Date(Math.ceil((Date.now() + msFromNow) / minute) * minute);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(at.getHours())}:${pad(at.getMinutes())}`;
}

const ICONS = {
  stop: '<svg viewBox="0 0 16 16"><rect x="4.5" y="4.5" width="7" height="7" rx="1" /></svg>',
  play: '<svg viewBox="0 0 16 16"><path d="M5.5 3.5l7 4.5-7 4.5z" /></svg>',
  retry: '<svg viewBox="0 0 16 16"><path d="M12.5 8a4.5 4.5 0 1 1-1.4-3.2M12.5 3v2.5H10" /></svg>',
  folder: '<svg viewBox="0 0 16 16"><path d="M1.5 4.5v8h13v-7h-6l-1.5-2h-5.5z" /></svg>',
  remove: '<svg viewBox="0 0 16 16"><path d="M4.5 4.5l7 7M11.5 4.5l-7 7" /></svg>',
};

// ---------------------------------------------------------------- views

/**
 * Switch between the download list, the settings and the channel picker.
 * Nothing else sets the views' hidden flags or lights up the settings button.
 */
function showView(name: View) {
  if (name === "settings" && shownView !== "settings") behindSettings = shownView;
  shownView = name;
  viewMain.hidden = name !== "main";
  viewSettings.hidden = name !== "settings";
  viewChannel.hidden = name !== "channel";
  settingsButton.classList.toggle("active", name === "settings");
  // A hidden paste box loses the keyboard; give it back so Ctrl+V works at once.
  if (name === "main") urlInput.focus();
  // The default quality or the download list may have changed since the picker was last seen.
  if (name === "channel") picker.refresh();
}

// ---------------------------------------------------------------- tools

function showToolVersions(info: ToolsInfo) {
  toolVersions.textContent = `yt-dlp ${info.ytdlp} · ffmpeg ${info.ffmpeg} · deno ${info.deno}`;
}

/** On launch: install anything missing and update the tools, without blocking the window. */
function startToolSetup() {
  footStatus.classList.remove("error");
  footStatus.textContent = "starting…";
  updateButton.disabled = true;
  const setup = api.initTools();
  toolsReady = setup;
  setup.then(
    (info) => {
      showToolVersions(info);
      updateButton.disabled = false;
      // The footer belongs to the update of Siphon itself while that runs.
      if (updating) return;
      footStatus.textContent = info.notes.length > 0 ? info.notes.join(" · ") : `yt-dlp ${info.ytdlp}`;
    },
    (e) => {
      footStatus.classList.add("error");
      footStatus.textContent = `${errorText(e)} (click to retry)`;
      footStatus.onclick = () => {
        footStatus.onclick = null;
        startToolSetup();
      };
    },
  );
}

/** The "check for updates" button in settings. */
async function checkForUpdates() {
  updateButton.disabled = true;
  const check = api.checkUpdates();
  // New downloads wait until the check is over, whatever its result.
  toolsReady = check.catch(() => undefined);
  try {
    const info = await check;
    showToolVersions(info);
    footStatus.textContent = info.notes.length > 0 ? info.notes.join(" · ") : "everything is up to date";
  } catch (e) {
    footStatus.textContent = errorText(e);
  } finally {
    updateButton.disabled = false;
  }
}

// ---------------------------------------------------------------- prompts

/**
 * Put a question in the box above the list. Questions the app comes up with
 * wait their turn; one the user asked for themselves (`front`) shows at once.
 */
function ask(prompt: Prompt, options: { front?: boolean } = {}) {
  // A note must never keep a question waiting. One that is on show gives
  // way to whatever comes next; one that has not been seen yet stays at the
  // back, and questions go in ahead of it.
  if (prompts[0]?.passive) prompts.shift();
  const firstNote = prompts.findIndex((waiting) => waiting.passive);
  const beforeNotes = firstNote === -1 ? prompts.length : firstNote;
  if (prompt.passive) prompts.push(prompt);
  else prompts.splice(options.front ? 0 : beforeNotes, 0, prompt);
  renderPrompt();
  // The box sits above the list and may have been scrolled out of sight.
  if (options.front) promptBox.scrollIntoView({ block: "nearest" });
}

function renderPrompt() {
  const prompt = prompts[0];
  promptBox.hidden = !prompt;
  // The question's own controls. They are left where they are when they
  // are already on show: taking a tick box out and putting it back would
  // lose the keyboard's place in it. Anything else that was there goes.
  const extra = prompt?.extra ?? null;
  if (promptExtra.firstElementChild !== extra) promptExtra.replaceChildren(...(extra ? [extra] : []));
  promptExtra.hidden = !extra;
  if (!prompt) return;
  promptText.textContent = prompt.text;
  promptButtons.replaceChildren();
  for (const action of prompt.actions) {
    const button = document.createElement("button");
    button.className = `text-btn${action.primary ? " primary" : ""}`;
    button.textContent = action.label;
    button.disabled = action.enabled ? !action.enabled() : false;
    button.onclick = () => {
      if (!action.keep) {
        prompts.shift();
        renderPrompt();
      }
      action.run();
    };
    promptButtons.append(button);
  }
}

/** Playlists are never downloaded without asking first. */
function askAboutPlaylist(playlist: PlaylistInfo) {
  const count = playlist.entries.length;
  if (count === 0) {
    setStatus(`"${playlist.title}" has no videos that can be downloaded`, true);
    return;
  }
  const target = batchTarget();
  const label = outputLabel(target.quality, target.format);
  ask({
    text: `"${playlist.title}" is a playlist with ${plural(count, "video")}. Add them all as ${label}?`,
    actions: [
      {
        label: `add ${plural(count, "video")}`,
        primary: true,
        run: () => {
          // The videos of one Instagram post share the post's numbers; other playlists have none to share.
          const added = addBatch(playlist.entries.map((e) => ({ url: e.url, title: e.title, stats: playlist.stats })));
          reportAdded(added, count, "video");
        },
      },
      { label: "no", run: () => {} },
    ],
  });
}

/** A channel among pasted links is never queued as it is; its videos are chosen in the channel view. */
function askAboutChannel(channel: ChannelRef) {
  ask({
    text: `${channel.url.replace(/^https:\/\/www\./, "")} is a YouTube channel. Open it to choose videos?`,
    actions: [
      {
        label: "choose videos",
        primary: true,
        run: () =>
          void openChannel(channel.url, channel.tab).then((opened) => {
            // The link is in neither the list nor the paste box any more. If
            // the channel could not be read, or another lookup took over,
            // the question comes back so that it is not lost.
            if (!opened) askAboutChannel(channel);
          }),
      },
      { label: "no", run: () => {} },
    ],
  });
}

// ---------------------------------------------------------------- pasted links

/** Handle whatever is in the box: one link opens the card, several go straight to the list. */
function submit() {
  const lines = urlInput.value
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  if (lines.length === 0) return;
  // A line normally holds one link, but several separated by spaces also work.
  const found = lines.map((line) => line.split(/\s+/).filter(isLink));
  const links = [...new Set(found.flat())];
  const skipped = found.filter((linksInLine) => linksInLine.length === 0).length;
  if (links.length === 0) {
    setStatus("That doesn't look like a link", true);
    return;
  }
  if (links.length === 1 && skipped === 0) {
    void lookUp(links[0]);
    return;
  }

  lookupToken++;
  // A lookup that was still running is out of date now and will not free the button itself.
  fetchButton.disabled = false;
  hideCard();
  const added = addBatch(links.map((url) => ({ url, title: null })));
  reportAdded(added, links.length, "link", skipped);
  clearInput();
}

/** Queue several links at the default quality and format. Returns how many were new. */
function addBatch(items: { url: string; title: string | null; stats?: VideoStats | null }[]): number {
  const target = batchTarget();
  let added = 0;
  for (const item of items) {
    // One YouTube video can be written several ways (watch?v=, /shorts/, youtu.be);
    // other links are the same only when they are spelled the same.
    const videoId = youtubeId(item.url);
    const pending = jobs.some(
      (j) =>
        (videoId !== null ? j.videoId === videoId : j.url === item.url) &&
        j.quality === target.quality &&
        j.format === target.format &&
        j.status !== "done",
    );
    if (pending) continue;
    const job = newJob(item.url, item.title ?? item.url, target.quality, target.format);
    job.resolved = false;
    job.stats = item.stats ?? null;
    jobs.push(job);
    renderJob(job);
    added++;
  }
  persist();
  pump();
  return added;
}

/**
 * The line under the paste box after links, a playlist or a channel's videos
 * went into the list. Pasted links are called links: what each one is (a
 * video, a playlist, a channel) is only known once it has been read.
 */
function reportAdded(added: number, offered: number, noun: "video" | "link", linesWithoutLink = 0) {
  const target = batchTarget();
  const notes = [`added ${plural(added, noun)} as ${outputLabel(target.quality, target.format)}`];
  if (offered > added) notes.push(`${offered - added} already in the list`);
  if (linesWithoutLink > 0) notes.push(`skipped ${plural(linesWithoutLink, "line")} with no link`);
  if (waitingYouTube() > pacer.available(performance.now())) {
    notes.push("big YouTube batches are slowed down to about two a minute so YouTube doesn't block you");
  }
  setStatus(notes.join(" · "));
}

async function lookUp(url: string, wholePlaylist = false) {
  const token = ++lookupToken;
  hideCard();
  fetchButton.disabled = true;
  setStatus(wholePlaylist ? "reading playlist…" : "reading link…");
  try {
    await toolsReady;
    const result = await api.analyze(url, wholePlaylist);
    if (token !== lookupToken) return;
    setStatus("");
    if (result.kind === "channel") {
      void openChannel(result.url, result.tab);
    } else if (result.kind === "playlist") {
      askAboutPlaylist(result);
      clearInput();
    } else if (cardQualityList(result).length === 0) {
      setStatus("Nothing downloadable was found at that link", true);
    } else {
      showCard(result, url);
    }
  } catch (e) {
    if (token === lookupToken) setStatus(explain(errorText(e), isYouTubeAddress(url)), true);
  } finally {
    if (token === lookupToken) fetchButton.disabled = false;
  }
}

function clearInput() {
  urlInput.value = "";
  resizeInput();
}

/** Grow the box to fit the pasted lines, up to the CSS maximum. */
function resizeInput() {
  urlInput.style.height = "auto";
  urlInput.style.height = `${urlInput.scrollHeight + 2}px`;
}

// ---------------------------------------------------------------- channel view

/** The channel view (channel.ts) reaches the rest of the window only through these. */
const picker = createChannelPicker({
  targetLabel: () => {
    const target = batchTarget();
    return outputLabel(target.quality, target.format);
  },
  list: async (url, tab, start) => {
    await toolsReady;
    try {
      return await api.listChannel(url, tab, start);
    } catch (e) {
      // Channels are YouTube's; the view shows the message as it gets it.
      throw new Error(explain(errorText(e), true));
    }
  },
  inList: (videoId) => {
    const target = batchTarget();
    return jobs.some((j) => j.videoId === videoId && j.quality === target.quality && j.format === target.format);
  },
  add: (items) => {
    const added = addBatch(items);
    reportAdded(added, items.length, "video");
    showView("main");
  },
  close: () => showView("main"),
});

/**
 * Read a channel's first page, and only then leave the main view. A
 * mistyped channel link pasted on its own therefore ends like any other
 * failed lookup: the reason under the paste box and the link still in it.
 * Resolves to whether the channel view was opened.
 */
async function openChannel(url: string, tab: ChannelTab): Promise<boolean> {
  const token = ++lookupToken;
  hideCard();
  fetchButton.disabled = true;
  setStatus("reading channel…");
  try {
    await picker.load(url, tab);
    // Overtaken by a newer lookup.
    if (token !== lookupToken) return false;
    clearInput();
    setStatus("");
    // Settings were opened in the meantime: leave them in front, with the channel waiting behind.
    if (shownView === "settings") behindSettings = "channel";
    else showView("channel");
    return true;
  } catch (e) {
    if (token === lookupToken) setStatus(errorText(e), true);
    return false;
  } finally {
    if (token === lookupToken) fetchButton.disabled = false;
  }
}

// ---------------------------------------------------------------- video card

function hideCard() {
  current = null;
  card.hidden = true;
}

/**
 * Everything on the first row of the card: each resolution the video has in
 * any format (MKV accepts every stream, so its list is the full one), then
 * "audio" and "thumbnail" when the link offers them.
 */
function cardQualityList(info: VideoInfo): string[] {
  const qualities = info.video.mkv.map((o) => o.quality);
  if (info.hasAudio) qualities.push("audio");
  if (info.hasThumbnail) qualities.push("thumbnail");
  return qualities;
}

/** The wanted resolution if the list has it, otherwise the closest one below, then above. */
function pickQuality(options: QualityOption[], wanted: string): QualityOption | undefined {
  const exact = options.find((o) => o.quality === wanted);
  if (exact) return exact;
  const below = options.filter((o) => Number(o.quality) <= Number(wanted));
  return below[below.length - 1] ?? options[0];
}

function chip(label: string, selected: boolean, onClick: () => void): HTMLButtonElement {
  const button = document.createElement("button");
  button.textContent = label;
  button.classList.toggle("selected", selected);
  button.onclick = onClick;
  return button;
}

function showCard(info: VideoInfo, pastedUrl: string) {
  current = info;
  cardTitle.textContent = info.title;
  cardMeta.textContent = [info.uploader, info.duration ? formatDuration(info.duration) : null]
    .filter(Boolean)
    .join(" · ");

  // Start from the defaults in settings each time.
  choice.videoFormat = settings.defaultFormat;
  choice.audioFormat = "mp3";
  choice.cover = false;
  const qualities = cardQualityList(info);
  const wantsAudio = settings.defaultQuality === "mp3" && info.hasAudio;
  const video =
    pickQuality(info.video[choice.videoFormat], settings.defaultQuality) ??
    pickQuality(info.video.mkv, settings.defaultQuality);
  choice.quality = wantsAudio ? "audio" : (video?.quality ?? qualities[0]);

  renderCard();
  card.hidden = false;

  // A video opened from inside a playlist: offer the rest, but only on request.
  const playlistButton = $<HTMLButtonElement>("btn-playlist");
  playlistButton.hidden = !/[?&]list=/.test(pastedUrl);
  playlistButton.onclick = () => lookUp(pastedUrl, true);
}

/**
 * What the current choice would download, or why it can't be done.
 * Nothing is ever switched to another format behind the user's back.
 */
function describeChoice(info: VideoInfo): { detail: string; approxBytes: number | null; problem?: string } {
  const size = (bytes: number | null) => (bytes ? `≈ ${formatBytes(bytes)}` : "size unknown");
  if (choice.quality === "thumbnail") {
    return { detail: "the video's thumbnail as a JPG, best available", approxBytes: null };
  }
  if (choice.quality === "audio") {
    const bytes = info.audio[choice.audioFormat];
    const cover = info.hasThumbnail ? " · thumbnail as cover art" : "";
    return { detail: `audio only · ${size(bytes)}${cover}`, approxBytes: bytes };
  }

  const format = choice.videoFormat;
  const option = info.video[format].find((o) => o.quality === choice.quality);
  if (option) {
    const detail = [option.detail, size(option.approxBytes)].filter(Boolean).join(" · ");
    return { detail, approxBytes: option.approxBytes };
  }
  const others = VIDEO_FORMATS.filter(
    (f) => f !== format && info.video[f].some((o) => o.quality === choice.quality),
  ).map(formatName);
  const quality = qualityLabel(choice.quality);
  return {
    detail: "",
    approxBytes: null,
    problem: `${quality} isn't available as ${formatName(format)} for this video without re-encoding. Available as ${others.join(" or ")}.`,
  };
}

function renderCard() {
  const info = current;
  if (!info) return;
  const isVideo = choice.quality !== "audio" && choice.quality !== "thumbnail";

  // Row 1: resolutions, audio, thumbnail.
  cardQualities.replaceChildren();
  for (const quality of cardQualityList(info)) {
    const label = quality === "audio" || quality === "thumbnail" ? quality : qualityLabel(quality);
    const button = chip(label, quality === choice.quality, () => {
      choice.quality = quality;
      renderCard();
    });
    const isResolution = quality !== "audio" && quality !== "thumbnail";
    const missing = isResolution && !info.video[choice.videoFormat].some((o) => o.quality === quality);
    // Resolutions the chosen format can't hold are shown struck through.
    button.classList.toggle("unavailable", isVideo && missing);
    cardQualities.append(button);
  }

  // Row 2: the file format for that kind of download.
  cardFormatRow.hidden = choice.quality === "thumbnail";
  cardFormats.replaceChildren();
  if (isVideo) {
    for (const format of VIDEO_FORMATS) {
      cardFormats.append(
        chip(formatName(format), format === choice.videoFormat, () => {
          choice.videoFormat = format;
          renderCard();
        }),
      );
    }
  } else if (choice.quality === "audio") {
    for (const format of AUDIO_FORMATS) {
      cardFormats.append(
        chip(formatName(format), format === choice.audioFormat, () => {
          choice.audioFormat = format;
          renderCard();
        }),
      );
    }
  }

  // The cover tick box: video only, and WebM files can't hold a cover.
  const coverPossible = isVideo && info.hasThumbnail && choice.videoFormat !== "webm";
  coverLabel.hidden = !isVideo || !info.hasThumbnail;
  coverLabel.classList.toggle("disabled", !coverPossible);
  coverLabel.title = coverPossible ? "Embed the thumbnail as the file's cover" : "WebM files can't hold a cover image";
  coverBox.disabled = !coverPossible;
  if (!coverPossible) choice.cover = false;
  coverBox.checked = choice.cover;

  const result = describeChoice(info);
  cardDetail.textContent = result.problem ?? result.detail;
  cardDetail.classList.toggle("error", Boolean(result.problem));
  downloadButton.disabled = Boolean(result.problem);
}

function downloadFromCard() {
  const info = current;
  if (!info) return;
  const result = describeChoice(info);
  if (result.problem) return;
  const format =
    choice.quality === "thumbnail" ? "jpg" : choice.quality === "audio" ? choice.audioFormat : choice.videoFormat;
  const job = newJob(info.url, info.title, choice.quality, format);
  job.cover = choice.cover && choice.quality !== "audio" && choice.quality !== "thumbnail";
  job.approxBytes = result.approxBytes;
  job.resolved = true;
  job.stats = info.stats;
  jobs.push(job);
  renderJob(job);
  persist();
  pump();
  hideCard();
  clearInput();
  urlInput.focus();
}

// ---------------------------------------------------------------- download list

function newJob(url: string, title: string, quality: string, format: string): Job {
  return {
    id: crypto.randomUUID(),
    url,
    videoId: youtubeId(url),
    title,
    quality,
    format,
    cover: false,
    approxBytes: null,
    resolved: true,
    status: "queued",
    stage: "",
    attempt: 0,
    launched: false,
    autoRetries: 0,
    started: false,
    percent: null,
    earlierBytes: 0,
    stageBytes: 0,
    downloaded: null,
    total: null,
    speed: null,
    eta: null,
    path: null,
    error: null,
    note: null,
    stats: null,
    statsSaved: false,
  };
}

/**
 * The pace for YouTube downloads. A dev build can shrink the numbers through
 * localStorage, e.g. siphon.pace = {"capacity":2,"refillMs":10000,"pauseMs":30000},
 * to watch the slowing without queuing a hundred videos. Release builds ignore it.
 */
function paceConfig(): PaceConfig {
  const config = { ...DEFAULT_PACE };
  if (!import.meta.env.DEV) return config;
  try {
    const saved: unknown = JSON.parse(localStorage.getItem("siphon.pace") ?? "null");
    if (typeof saved !== "object" || saved === null) return config;
    for (const key of ["capacity", "refillMs", "pauseMs"] as const) {
      const value = (saved as Record<string, unknown>)[key];
      if (typeof value === "number" && Number.isFinite(value) && value > 0) config[key] = value;
    }
  } catch {
    // Not valid JSON: the normal pace applies.
  }
  return config;
}

/** How many YouTube videos are waiting in line. */
function waitingYouTube(): number {
  return jobs.filter((j) => j.status === "queued" && j.videoId !== null).length;
}

/**
 * Start queued downloads until the limit is reached. YouTube videos also
 * need a slot from the pacer, so a big batch trickles out instead of
 * hammering YouTube. Safe to call at any time, any number of times.
 */
function pump() {
  // Siphon is about to close for its update; what waits is kept with the list.
  if (updating) {
    renderSummary();
    return;
  }
  const running = jobs.filter((j) => j.status === "running").length;
  const queued = jobs
    .filter((j) => j.status === "queued")
    .map((j) => ({ id: j.id, youtube: j.videoId !== null }));
  const plan = planStarts(queued, running, MAX_ACTIVE, pacer, performance.now());
  for (const id of plan.start) {
    const job = jobs.find((j) => j.id === id);
    if (job) void startJob(job);
  }

  // A finished download calls pump() by itself; a slot that frees up does
  // not. So while YouTube videos are held back, look again every few seconds.
  if (plan.held > 0 && paceTimer === null) {
    paceTimer = window.setInterval(pump, PACE_CHECK_MS);
  } else if (plan.held === 0 && paceTimer !== null) {
    window.clearInterval(paceTimer);
    paceTimer = null;
  }
  renderSummary();
}

function failJob(job: Job, message: string) {
  job.status = "failed";
  job.error = message;
  renderJob(job);
  persist();
  pump();
}

/** Did this YouTube download fail because YouTube is turning the whole connection away? */
function wasRefused(job: Job, message: string): boolean {
  return job.videoId !== null && isYouTubeRefusal(message);
}

/**
 * YouTube refused: the download is not at fault, so it goes back in line
 * instead of failing, and the pacer makes every YouTube download wait.
 * Trying again at once would only make the refusals last longer.
 */
function waitOutRefusal(job: Job) {
  pacer.refused(performance.now());
  job.status = "queued";
}

/**
 * For a link added in bulk: check that the default quality and format can
 * be had for this video, and note its size. Returns a reason if it can't.
 */
function resolveBatchJob(job: Job, info: VideoInfo): string | null {
  job.title = info.title;
  // The videos of an Instagram post already carry the post's numbers; those are the ones to keep.
  if (!job.stats) job.stats = info.stats;
  if (job.quality === "audio") {
    if (!info.hasAudio) return "This link has no audio to download";
    job.approxBytes = info.audio[job.format as AudioFormat] ?? null;
    return null;
  }

  const format = job.format as VideoFormat;
  const options = info.video[format];
  if (options.length === 0) {
    const others = VIDEO_FORMATS.filter((f) => info.video[f].length > 0).map(formatName);
    return others.length > 0
      ? `Not available as ${formatName(format)} without re-encoding. Available as ${others.join(" or ")}.`
      : "Nothing downloadable was found at that link";
  }
  const picked = pickQuality(options, job.quality)!;
  job.approxBytes = picked.approxBytes;
  // Say so when the format, not the video, is what limits the resolution.
  const wantedExists = info.video.mkv.some((o) => o.quality === job.quality);
  if (picked.quality !== job.quality && wantedExists) {
    job.note = `${qualityLabel(job.quality)} not available as ${formatName(format)}, got ${picked.label}`;
  }
  return null;
}

async function startJob(job: Job) {
  const attempt = ++job.attempt;
  /** False once this attempt was stopped, removed or restarted while we waited. */
  const stillCurrent = () => job.attempt === attempt && job.status === "running" && jobs.includes(job);

  job.status = "running";
  job.stage = "starting";
  job.launched = false;
  job.earlierBytes = 0;
  job.stageBytes = 0;
  job.error = null;
  job.speed = null;
  job.eta = null;
  renderJob(job);

  try {
    await toolsReady;
    if (!stillCurrent()) return;

    // Links added in bulk still need their title and size looked up.
    if (!job.resolved) {
      job.stage = "reading link";
      renderJob(job);
      const info = await api.analyze(job.url);
      if (!stillCurrent()) return;
      if (info.kind === "playlist") {
        removeJob(job);
        askAboutPlaylist(info);
        pump();
        return;
      }
      if (info.kind === "channel") {
        removeJob(job);
        askAboutChannel(info);
        pump();
        return;
      }
      const problem = resolveBatchJob(job, info);
      if (problem) {
        failJob(job, problem);
        return;
      }
      job.resolved = true;
      job.stage = "starting";
      renderJob(job);
      persist();
    }

    const started = await api.startDownload({
      id: job.id,
      url: job.url,
      quality: job.quality,
      format: job.format,
      cover: job.cover,
      approxBytes: job.approxBytes,
    });
    if (!stillCurrent()) {
      // Stopped in the instant before yt-dlp launched: stop it for real now.
      void api.cancelDownload(job.id);
      return;
    }
    job.launched = true;
    if (!started.diskChecked && job.quality !== "thumbnail" && !job.note) {
      job.note = "size unknown, disk space not checked";
    }
    renderJob(job);
  } catch (e) {
    if (!stillCurrent()) return;
    const message = errorText(e);
    if (wasRefused(job, message)) {
      waitOutRefusal(job);
      renderJob(job);
      persist();
      pump();
    } else {
      failJob(job, explain(message, isYouTubeAddress(job.url)));
    }
  }
}

function stopJob(job: Job) {
  if (job.status === "running" && job.launched) {
    // The "finished" event that follows marks it as stopped.
    void api.cancelDownload(job.id);
    return;
  }
  if (job.status === "queued" || job.status === "running") {
    job.status = "stopped";
    renderJob(job);
    persist();
    pump();
  }
}

function resumeJob(job: Job) {
  job.autoRetries = 0;
  job.status = "queued";
  renderJob(job);
  persist();
  pump();
}

function removeJob(job: Job) {
  removeJobs([job]);
}

/** Take several rows off the list in one go; the list is saved once, not once per row. */
function removeJobs(gone: Job[]) {
  const leaving = new Set(gone);
  jobs = jobs.filter((j) => !leaving.has(j));
  for (const job of gone) {
    rows.get(job.id)?.remove();
    rows.delete(job.id);
  }
  renderSummary();
  persist();
}

/** A row that has nothing downloaded yet: waiting in line, or stopped before it got anywhere. */
function neverStarted(job: Job): boolean {
  return (job.status === "queued" || job.status === "stopped") && !job.started;
}

/** The "resume all" link: everything stopped or failed goes back in line, saved and started once. */
function resumeAll() {
  for (const job of jobs) {
    if (job.status !== "stopped" && job.status !== "failed") continue;
    job.autoRetries = 0;
    job.status = "queued";
    renderJob(job);
  }
  persist();
  pump();
}

/**
 * Video and audio usually arrive as two separate downloads. This folds them
 * into one overall figure so the bar doesn't run from 0 to 100 twice.
 */
function applyProgress(job: Job, event: Extract<DownloadEvent, { type: "progress" }>) {
  const wasDownloading = ["video", "audio", "download"].includes(job.stage);
  if (wasDownloading && event.stage !== job.stage) {
    job.earlierBytes += job.stageBytes;
  }
  job.stage = event.stage;
  job.speed = event.speed;
  job.eta = event.eta;
  if (event.downloaded === null) return;
  if (!job.started) {
    // Saved once, right away: "remove waiting" must not take this row after a restart.
    job.started = true;
    persist();
  }
  job.stageBytes = event.total ?? event.downloaded;

  job.downloaded = job.earlierBytes + event.downloaded;
  if (event.total) {
    const known = job.earlierBytes + event.total;
    // While the video part is downloading, the audio still to come is only
    // known from the estimate made when the link was read.
    const expectMore = event.stage === "video" && job.quality !== "audio";
    job.total = expectMore ? Math.max(known, job.approxBytes ?? 0) : known;
    job.percent = Math.min(100, (job.downloaded / job.total) * 100);
  } else {
    job.total = null;
  }
}

function onDownloadEvent(event: DownloadEvent) {
  const job = jobs.find((j) => j.id === event.id);
  if (!job) return;

  if (event.type === "progress") {
    applyProgress(job, event);
  } else if (event.type === "stage") {
    job.stage = event.stage;
    job.speed = null;
    job.eta = null;
  } else {
    job.launched = false;
    if (event.ok) {
      job.status = "done";
      job.percent = 100;
      job.path = event.path;
      job.total = event.bytes ?? job.total;
      if (job.videoId !== null) pacer.succeeded();
    } else if (event.cancelled) {
      job.status = "stopped";
    } else if (wasRefused(job, event.error ?? "")) {
      // Before the automatic retry below: a retry into a refusal only makes it last longer.
      waitOutRefusal(job);
    } else if (TEMPORARY_FAILURE.test(event.error ?? "") && job.autoRetries < MAX_AUTO_RETRIES) {
      // Back of the line for another go; it continues from what it already has.
      job.autoRetries++;
      job.status = "queued";
      job.note = `retry ${job.autoRetries} of ${MAX_AUTO_RETRIES}`;
    } else {
      // One failure never stops the rest of the list.
      job.status = "failed";
      job.error = explain(event.error ?? "Download failed", isYouTubeAddress(job.url));
    }
    persist();
    pump();
  }
  renderJob(job);
}

// ---------------------------------------------------------------- rendering

function createRow(job: Job): HTMLElement {
  const row = document.createElement("div");
  row.innerHTML = `
    <div class="row-top">
      <div class="row-title"></div>
      <span class="row-pct"></span>
      <div class="row-buttons">
        <button class="row-action"></button>
        <button class="row-remove" title="Remove from list">${ICONS.remove}</button>
      </div>
    </div>
    <div class="row-sub"><span></span><span></span></div>
    <div class="bar"><div class="bar-fill"></div></div>`;
  row.querySelector<HTMLElement>(".row-action")!.onclick = () => onRowAction(job);
  row.querySelector<HTMLElement>(".row-remove")!.onclick = () => removeJob(job);
  rows.set(job.id, row);
  list.append(row);
  return row;
}

function onRowAction(job: Job) {
  if (job.status === "running" || job.status === "queued") stopJob(job);
  else if (job.status === "done") {
    if (job.path) void revealItemInDir(job.path);
    else void api.openDownloadFolder();
  } else resumeJob(job);
}

/** Left and right halves of the small grey line under the title. */
function describe(job: Job): [string, string] {
  const output = outputLabel(job.quality, job.format);
  const bytes =
    job.downloaded !== null
      ? job.total
        ? `${formatBytes(job.downloaded)} / ${formatBytes(job.total)}`
        : formatBytes(job.downloaded)
      : "";
  switch (job.status) {
    case "queued":
      return [[output, "waiting", job.note].filter(Boolean).join(" · "), ""];
    case "stopped":
      return [`${output} · stopped, resume to continue`, bytes];
    case "failed":
      return [`failed · ${job.error ?? "Download failed"}`, ""];
    case "done": {
      const parts = [output, "done"];
      if (job.note && job.note.includes("not available")) parts.push(job.note);
      return [parts.join(" · "), job.total ? formatBytes(job.total) : ""];
    }
    case "running": {
      const parts = [output, job.stage];
      if (job.speed) parts.push(formatSpeed(job.speed));
      if (job.eta !== null && job.speed) parts.push(`${formatEta(job.eta)} left`);
      if (job.note) parts.push(job.note);
      return [parts.join(" · "), bytes];
    }
  }
}

/** Steps with no measurable progress, shown with a pulsing bar. */
const BUSY_STAGES = ["starting", "reading link", "merging", "converting", "adding cover", "finishing"];

function renderJob(job: Job) {
  const row = rows.get(job.id) ?? createRow(job);
  const busy = job.status === "running" && BUSY_STAGES.includes(job.stage);
  row.className = `row ${job.status}${busy ? " busy" : ""}`;

  const title = row.querySelector<HTMLElement>(".row-title")!;
  if (title.textContent !== job.title) {
    title.textContent = job.title;
    title.title = job.title;
  }

  const [left, right] = describe(job);
  const sub = row.querySelectorAll<HTMLElement>(".row-sub span");
  sub[0].textContent = left;
  sub[1].textContent = right;

  const showPercent = job.percent !== null && job.status !== "queued" && job.status !== "failed";
  row.querySelector<HTMLElement>(".row-pct")!.textContent = showPercent
    ? `${Math.floor(job.percent!)}%`
    : "";
  row.querySelector<HTMLElement>(".bar-fill")!.style.width = `${job.percent ?? 0}%`;

  const action = row.querySelector<HTMLButtonElement>(".row-action")!;
  const [icon, tip] =
    job.status === "running" || job.status === "queued"
      ? [ICONS.stop, "Stop (keeps what is downloaded)"]
      : job.status === "done"
        ? [ICONS.folder, "Show in folder"]
        : job.status === "failed"
          ? [ICONS.retry, "Try again"]
          : [ICONS.play, "Resume"];
  if (action.title !== tip) {
    action.innerHTML = icon;
    action.title = tip;
  }
  row.querySelector<HTMLButtonElement>(".row-remove")!.hidden = job.status === "running";
  renderSummary();
}

/**
 * The head of the list: the one-line tally ("2 running · 5 waiting · 3 done · 1 failed"),
 * the links that apply right now, and the note about slowed YouTube downloads.
 */
function renderSummary() {
  downloadsSection.hidden = jobs.length === 0;
  const count = (status: JobStatus) => jobs.filter((j) => j.status === status).length;
  const parts: string[] = [];
  const add = (n: number, word: string) => n > 0 && parts.push(`${n} ${word}`);
  add(count("running"), "running");
  add(count("queued"), "waiting");
  add(count("stopped"), "stopped");
  add(count("done"), "done");
  add(count("failed"), "failed");
  summary.textContent = parts.join(" · ");
  statsButton.hidden = count("done") === 0;
  // The two bulk links only show when they save more than one click.
  resumeAllButton.hidden = count("stopped") + count("failed") < 2;
  removeWaitingButton.hidden = jobs.filter(neverStarted).length < 2;
  clearButton.hidden = count("done") === 0;
  renderSlowNote();
  refreshUpdatePrompt();
}

/** The grey line under the list head: why YouTube downloads are waiting, whenever they are. */
function renderSlowNote() {
  const now = performance.now();
  const waiting = waitingYouTube();
  const hold = pacer.hold(now);
  const held = waiting > 0 && hold !== null;
  let text = "";
  if (held) {
    text =
      "until" in hold
        ? `YouTube asked this connection to slow down · continuing at ${clockTime(hold.until - now)}`
        : "YouTube is still refusing downloads from this connection";
  } else {
    // Shown from the moment a big batch is added, not only once the free slots are used up.
    const free = pacer.available(now);
    if (waiting > free) {
      const minutes = Math.max(1, Math.ceil(((waiting - free) * pace.refillMs) / 60_000));
      text = `going slowly so YouTube doesn't block you · about ${minutes} min left`;
    }
  }
  slowText.textContent = text;
  slowNote.hidden = text === "";
  // Only a hold can be cut short; the ordinary slowing has nothing to skip.
  tryNowButton.hidden = !held;
}

// ---------------------------------------------------------------- stats file

/**
 * The "save stats" link. What goes into the file is settled the moment the
 * link is pressed: a download that finishes while the question is open
 * belongs in the next file, not in one that was described without it.
 */
function askAboutStats() {
  if (statsBusy) return;
  const snapshot = jobs.filter((j) => j.status === "done");
  if (snapshot.length === 0) return;
  const lines = statsRows(snapshot);
  const files = lines.reduce((n, line) => n + line.files.length, 0);
  const earlier = statsRows(snapshot.filter((j) => j.statsSaved)).length;
  const unfinished = jobs.filter((j) => j.status === "running" || j.status === "queued").length;

  let text = `Save stats for ${plural(lines.length, "video")}`;
  if (files !== lines.length) text += ` (${plural(files, "file")})`;
  text += ".";
  if (earlier > 0) text += ` ${earlier} of them ${earlier === 1 ? "was" : "were"} already in an earlier stats file.`;
  if (unfinished > 0) {
    const are = unfinished === 1 ? "is" : "are";
    text += ` ${plural(unfinished, "download")} ${are} still running and ${are} not included.`;
  }
  text += " Tick what the file should hold, then pick its type:";

  const ticks = statsTicks();
  statsBusy = true;
  const saveAs = (formats: StatsFormat[]) => () => void saveStats(snapshot, lines, formats, ticks.picked());
  // A file with nothing in it cannot be saved.
  const somethingTicked = () => ticks.picked().length > 0;
  ask(
    {
      text,
      extra: ticks.element,
      actions: [
        { label: "text file", enabled: somethingTicked, run: saveAs(["txt"]) },
        { label: "CSV (Excel)", enabled: somethingTicked, run: saveAs(["csv"]) },
        { label: "both", enabled: somethingTicked, run: saveAs(["txt", "csv"]) },
        {
          label: "cancel",
          run: () => {
            statsBusy = false;
          },
        },
      ],
    },
    { front: true },
  );
}

/** How the line under the paste box begins when the choice of stats could not be kept for the next time. */
const CHOICE_NOT_KEPT = "Could not remember";

/**
 * Keep the choice of stats with the settings, so the boxes stand the same
 * the next time. `ticked` says whether these are the boxes as they stand
 * now, or the earlier choice coming back because they were left empty.
 */
async function rememberStatsFields(fields: StatsField[], ticked: boolean) {
  settings = { ...settings, statsFields: fields };
  try {
    await api.saveSettings(settings);
    // An earlier try that failed may still be on show; it no longer holds.
    if ((statusLine.textContent ?? "").startsWith(CHOICE_NOT_KEPT)) setStatus("");
  } catch (e) {
    const reason = errorText(e).replace(/[.\s]+$/, "");
    setStatus(
      ticked
        ? `${CHOICE_NOT_KEPT} what you ticked: ${reason}. It still applies to the file you save now.`
        : `${CHOICE_NOT_KEPT} your earlier choice: ${reason}.`,
      true,
    );
    // The question may have pushed the line out of sight.
    statusLine.scrollIntoView({ block: "nearest" });
  }
}

/**
 * The tick boxes of the "save stats" question: one for each thing a stats
 * file can hold, standing as they were left the last time. Every change is
 * kept with the settings at once, so the choice is made once and not for
 * each batch, whether or not a file is saved this time.
 */
function statsTicks(): { element: HTMLElement; picked: () => StatsField[] } {
  const element = document.createElement("div");
  element.className = "ticks";
  const boxes = new Map<StatsField, HTMLInputElement>();
  const picked = () => STATS_FIELDS.map((choice) => choice.field).filter((field) => boxes.get(field)?.checked);
  /** The choice as it stood when the question was asked. */
  const before = settings.statsFields;
  const changed = () => {
    const fields = picked();
    // Boxes left empty are no choice at all: there would be no file to save.
    // What stays remembered then is what was ticked before the question.
    if (fields.length > 0) void rememberStatsFields(fields, true);
    else void rememberStatsFields(before, false);
    // The buttons that save follow the boxes: greyed out while nothing is ticked.
    renderPrompt();
  };

  for (const { field, label, hint } of STATS_FIELDS) {
    const box = document.createElement("input");
    box.type = "checkbox";
    box.checked = settings.statsFields.includes(field);
    box.onchange = changed;
    const name = document.createElement("span");
    name.textContent = label;
    const tick = document.createElement("label");
    tick.className = "check";
    tick.title = hint;
    tick.append(box, name);
    boxes.set(field, box);
    element.append(tick);
  }

  const setAll = (ticked: boolean) => () => {
    for (const box of boxes.values()) box.checked = ticked;
    changed();
  };
  const link = (label: string, run: () => void) => {
    const button = document.createElement("button");
    button.className = "link-btn";
    button.textContent = label;
    button.onclick = run;
    return button;
  };
  const dot = document.createElement("span");
  dot.textContent = "·";
  const links = document.createElement("div");
  links.className = "tick-links";
  links.append(link("all", setAll(true)), dot, link("none", setAll(false)));
  element.append(links);

  return { element, picked };
}

/** How the line under the paste box begins when a stats file could not be saved. */
const STATS_FAILED = "Could not save the stats file:";

/**
 * Write the file for the downloads in `snapshot`. `lines` is what the file
 * will hold, one per video, and `fields` what it says about each of them.
 */
async function saveStats(snapshot: Job[], lines: StatsRow[], formats: StatsFormat[], fields: StatsField[]) {
  try {
    const saved = await api.saveStats(lines, formats, fields);
    for (const job of snapshot) job.statsSaved = true;
    persist();
    // An earlier try that failed may still be on show; it no longer holds.
    if ((statusLine.textContent ?? "").startsWith(STATS_FAILED)) setStatus("");

    let text = `Stats saved to ${folderLabel(saved.folder)}: ${saved.files.map(fileName).join(" and ")}`;
    if (saved.skipped > 0) text += ` · ${plural(saved.skipped, "row")} could not be written`;
    // Exactly the downloads that went into the file. "clear finished" would
    // also take those that finished since and are in no stats file yet.
    const stillListed = () => snapshot.filter((job) => jobs.includes(job));
    const actions: PromptAction[] = [];
    if (saved.files.length > 0) {
      actions.push({ label: "show in folder", keep: true, run: () => void revealItemInDir(saved.files[0]) });
    }
    if (stillListed().length > 0) {
      actions.push({
        label: `remove these ${stillListed().length} from the list`,
        run: () => removeJobs(stillListed()),
      });
    }
    actions.push({ label: "ok", run: () => {} });
    // A note rather than a question: a playlist or channel question that comes up later takes its place.
    ask({ text, actions, passive: true }, { front: true });
  } catch (e) {
    const reason = errorText(e).replace(/[.\s]+$/, "");
    setStatus(`${STATS_FAILED} ${reason}. Nothing was removed; try again.`, true);
    statusLine.scrollIntoView({ block: "nearest" });
  } finally {
    statsBusy = false;
  }
}

// ---------------------------------------------------------------- saved list

/**
 * Remember unfinished downloads so they can be resumed after a restart.
 * While there are any, the finished ones are remembered next to them, so an
 * interrupted batch comes back whole and one stats file can still cover all
 * of it. `n` is each row's place in the list, for putting the two back together.
 */
function persist(): Promise<void> {
  const unfinished: unknown[] = [];
  const finished: unknown[] = [];
  jobs.forEach((job, n) => {
    const { url, title, quality, format, cover, stats } = job;
    if (job.status === "done") {
      const { path, total, statsSaved, note } = job;
      finished.push({ url, title, quality, format, cover, path, total, stats, statsSaved, note, n });
    } else {
      const { approxBytes, resolved, status, percent, error, started } = job;
      unfinished.push({ url, title, quality, format, cover, approxBytes, resolved, status, percent, error, started, stats, n });
    }
  });
  const queue = api.saveQueue(unfinished);
  // Once everything has finished there is nothing to come back to: the next start shows an empty list.
  const done = api.saveFinished(unfinished.length > 0 ? finished : []);
  // Resolves once both are on disk, whether or not they could be written.
  return Promise.allSettled([queue, done]).then(() => undefined);
}

async function restore() {
  const saved = await api.loadQueue();
  if (!Array.isArray(saved)) return;
  /** The restored downloads, each with the place it had in the list. */
  const placed: { n: number; job: Job }[] = [];
  /**
   * False when the list was last saved by the previous version (kept as a
   * backup), which writes no places and knows nothing of the finished rows.
   * Those then belong to an older batch and must not come back.
   */
  let everyRowPlaced = true;
  for (const [index, item] of saved.entries()) {
    if (typeof item?.url !== "string" || typeof item?.quality !== "string") continue;
    // Lists saved by earlier versions had "mp3" as a quality and no format.
    const legacyMp3 = item.quality === "mp3";
    const quality = legacyMp3 ? "audio" : item.quality;
    const format = typeof item.format === "string" ? item.format : legacyMp3 ? "mp3" : "mp4";
    const job = newJob(item.url, String(item.title ?? item.url), quality, format);
    job.cover = item.cover === true;
    job.approxBytes = typeof item.approxBytes === "number" ? item.approxBytes : null;
    job.resolved = item.resolved !== false;
    // Nothing is running after a restart; wait for the user to resume.
    job.status = item.status === "failed" ? "failed" : "stopped";
    job.percent = typeof item.percent === "number" ? item.percent : null;
    // Lists saved before this flag existed: a saved percentage is the same sign.
    job.started = item.started === true || job.percent !== null;
    job.error = item.error ?? null;
    job.stats = isVideoStats(item.stats) ? item.stats : null;
    if (!Number.isFinite(item.n)) everyRowPlaced = false;
    placed.push({ n: Number.isFinite(item.n) ? item.n : index, job });
  }

  // The finished downloads belong to a batch that was interrupted. With
  // nothing left unfinished the list starts empty, as it always has.
  const finished: unknown =
    placed.length > 0 && everyRowPlaced ? await api.loadFinished().catch(() => null) : null;
  for (const item of Array.isArray(finished) ? finished : []) {
    if (typeof item?.url !== "string" || typeof item?.quality !== "string" || typeof item?.format !== "string") {
      continue;
    }
    const job = newJob(item.url, String(item.title ?? item.url), item.quality, item.format);
    job.cover = item.cover === true;
    job.status = "done";
    job.percent = 100;
    job.path = typeof item.path === "string" ? item.path : null;
    job.total = typeof item.total === "number" ? item.total : null;
    job.note = typeof item.note === "string" ? item.note : null;
    job.stats = isVideoStats(item.stats) ? item.stats : null;
    job.statsSaved = item.statsSaved === true;
    // Without a known place (it should have one) a finished download goes to the end.
    placed.push({ n: Number.isFinite(item.n) ? item.n : Number.MAX_SAFE_INTEGER, job });
  }

  placed.sort((a, b) => a.n - b.n);
  for (const { job } of placed) {
    jobs.push(job);
    renderJob(job);
  }
}

// ---------------------------------------------------------------- app update

function runningDownloads(): number {
  return jobs.filter((j) => j.status === "running").length;
}

/**
 * The update button in the footer, which is only there while a newer
 * version waits, and the line under "Siphon" in the settings.
 */
function renderAppUpdate(note: Parameters<typeof versionNote>[1] = appUpdate ?? "idle") {
  appUpdateButton.hidden = appUpdate === null;
  appUpdateButton.disabled = updating;
  appUpdateButton.title = appUpdate ? updateTitle(appUpdate) : "";
  appVersionNote.textContent = versionNote(appVersion, note);
  appCheckButton.textContent = appUpdate ? "update…" : "check for updates";
  appCheckButton.disabled = updating || checkingApp;
}

/**
 * Ask the releases page for a newer Siphon. At start-up this is silent:
 * without a connection there is nothing the user could do about it. A check
 * by hand says what it found.
 */
async function lookForAppUpdate(byHand: boolean) {
  if (updating || checkingApp) return;
  checkingApp = true;
  if (byHand) renderAppUpdate("checking");
  try {
    appUpdate = await api.checkAppUpdate();
    checkingApp = false;
    renderAppUpdate(appUpdate ?? (byHand ? "current" : "idle"));
  } catch (e) {
    checkingApp = false;
    // A version found earlier is still there to install.
    if (byHand) renderAppUpdate({ failed: errorText(e) });
    else renderAppUpdate();
  }
}

/** The update button: say what is new and offer to install it. */
function askAboutUpdate() {
  const update = appUpdate;
  if (!update || updating) return;
  showView("main");
  // Pressed a second time: the question that is already there comes to the front.
  const open = updatePrompt ? prompts.indexOf(updatePrompt) : -1;
  if (open !== -1) prompts.splice(open, 1);

  const extra = document.createElement("div");
  const { lines, more } = notesLines(update.notes);
  if (lines.length > 0) {
    // The notes come from the internet: every line goes in as text, never as markup.
    const notes = document.createElement("ul");
    notes.className = "update-notes";
    for (const line of lines) {
      const item = document.createElement("li");
      item.textContent = line;
      notes.append(item);
    }
    if (more) {
      const item = document.createElement("li");
      item.className = "more";
      item.textContent = "and more";
      notes.append(item);
    }
    extra.append(notes);
  }
  const wait = document.createElement("div");
  wait.className = "update-wait";
  extra.append(wait);

  const prompt: Prompt = {
    text: updateQuestion(update),
    extra,
    actions: [
      {
        label: "update now",
        primary: true,
        enabled: () => runningDownloads() === 0,
        run: () => {
          closeUpdatePrompt();
          void installAppUpdate();
        },
      },
      { label: "later", run: closeUpdatePrompt },
    ],
  };
  updatePrompt = prompt;
  updateWait = wait;
  showUpdateWait();
  ask(prompt, { front: true });
}

function closeUpdatePrompt() {
  updatePrompt = null;
  updateWait = null;
}

/** Write what the update waits for into its question; says whether that changed. */
function showUpdateWait(): boolean {
  if (!updatePrompt || !updateWait) return false;
  const blocker = updateBlocker(runningDownloads()) ?? "";
  const changed = updateWait.textContent !== blocker;
  updateWait.textContent = blocker;
  updateWait.hidden = blocker === "";
  // With no notes and nothing to wait for, the question has no middle part.
  const extra = updatePrompt.extra;
  if (extra) extra.hidden = blocker === "" && extra.childElementCount === 1;
  return changed;
}

/** Called whenever the downloads change: "update now" works once none is running. */
function refreshUpdatePrompt() {
  if (showUpdateWait() && prompts[0] === updatePrompt) renderPrompt();
}

/** Fetch the new version and install it. When this works, Siphon closes and comes back updated. */
async function installAppUpdate() {
  if (!appUpdate || updating) return;
  const blocker = updateBlocker(runningDownloads());
  if (blocker) {
    setStatus(blocker);
    return;
  }
  updating = true;
  renderAppUpdate();
  // What the footer said before, to put back if the update does not go through.
  const footBefore = { text: footStatus.textContent, error: footStatus.classList.contains("error"), click: footStatus.onclick };
  footStatus.onclick = null;
  footStatus.classList.remove("error");
  footStatus.textContent = "downloading update…";
  setStatus("");
  try {
    // Whatever is still waiting in the list comes back after the restart.
    await persist();
    await api.installAppUpdate();
  } catch (e) {
    updating = false;
    renderAppUpdate();
    footStatus.textContent = footBefore.text;
    footStatus.classList.toggle("error", footBefore.error);
    footStatus.onclick = footBefore.click;
    setStatus(`Could not update Siphon: ${errorText(e)}`, true);
    // Downloads that were held back for the update go on.
    pump();
  }
}

function onAppUpdateEvent(event: AppUpdateEvent) {
  if (!updating) return;
  if (event.type === "installing") {
    footStatus.textContent = "installing update · Siphon will reopen";
    return;
  }
  const percent = event.total ? ` ${Math.floor((event.downloaded / event.total) * 100)}%` : "…";
  footStatus.textContent = `downloading update${percent}`;
}

function setupAppUpdate() {
  renderAppUpdate();
  appUpdateButton.onclick = askAboutUpdate;
  // Once a newer version is known, the button in the settings leads to the same question.
  appCheckButton.onclick = () => (appUpdate ? askAboutUpdate() : void lookForAppUpdate(true));
  // A little after start-up, so the window is drawn first; then once a day
  // for a window that is left open.
  window.setTimeout(() => void lookForAppUpdate(false), FIRST_CHECK_MS);
  window.setInterval(() => void lookForAppUpdate(false), RECHECK_MS);
}

// ---------------------------------------------------------------- uninstall

const UNINSTALL_QUESTION =
  "Uninstall Siphon? The uninstaller opens and Siphon closes. " +
  "It removes everything Siphon put on this PC; your downloaded videos and stats files stay.";

/** The "uninstall Siphon" link in the settings. The uninstaller itself asks once more. */
function askAboutUninstall() {
  showView("main");
  // Pressed a second time: the question is there already.
  if (prompts.some((waiting) => waiting.text === UNINSTALL_QUESTION)) return;
  ask(
    {
      text: UNINSTALL_QUESTION,
      actions: [
        { label: "open the uninstaller", run: () => void openUninstaller() },
        { label: "cancel", run: () => {} },
      ],
    },
    { front: true },
  );
}

async function openUninstaller() {
  try {
    await persist();
    await api.uninstallApp();
  } catch (e) {
    setStatus(errorText(e), true);
  }
}

/** The link is only there for an installed copy: one built from the source has no uninstaller. */
async function setupUninstall() {
  $("btn-uninstall").onclick = askAboutUninstall;
  $("uninstall-row").hidden = !(await api.canUninstall().catch(() => false));
}

// ---------------------------------------------------------------- settings

function fillSelect(select: HTMLSelectElement, values: string[], label: (v: string) => string) {
  for (const value of values) select.add(new Option(label(value), value));
}

function showSettings() {
  $("set-folder").textContent = settings.downloadDir;
  $("set-folder").title = settings.downloadDir;
  $<HTMLSelectElement>("set-quality").value = settings.defaultQuality;
  $<HTMLSelectElement>("set-format").value = settings.defaultFormat;
  $<HTMLSelectElement>("set-cookies").value = settings.cookiesBrowser;
  // The default format only applies to video.
  $<HTMLSelectElement>("set-format").disabled = settings.defaultQuality === "mp3";
  folderName.textContent = folderLabel(settings.downloadDir);
}

async function updateSettings(change: Partial<Settings>) {
  settings = { ...settings, ...change };
  showSettings();
  try {
    await api.saveSettings(settings);
  } catch (e) {
    setStatus(errorText(e), true);
  }
}

function setupSettings() {
  const quality = $<HTMLSelectElement>("set-quality");
  const format = $<HTMLSelectElement>("set-format");
  const cookies = $<HTMLSelectElement>("set-cookies");
  fillSelect(quality, QUALITIES, qualityLabel);
  fillSelect(format, VIDEO_FORMATS, formatName);
  fillSelect(cookies, BROWSERS, (b) => b);
  quality.onchange = () => updateSettings({ defaultQuality: quality.value });
  format.onchange = () => updateSettings({ defaultFormat: format.value as VideoFormat });
  cookies.onchange = () => updateSettings({ cookiesBrowser: cookies.value });

  $("btn-folder-change").onclick = async () => {
    const picked = await open({ directory: true, defaultPath: settings.downloadDir });
    if (typeof picked === "string") await updateSettings({ downloadDir: picked });
  };
  updateButton.onclick = checkForUpdates;

  // Back to whichever view the settings were opened from.
  settingsButton.onclick = () => showView(shownView === "settings" ? behindSettings : "settings");
}

// ---------------------------------------------------------------- start-up

async function main() {
  const appWindow = getCurrentWindow();
  $("btn-min").onclick = () => appWindow.minimize();
  $("btn-close").onclick = () => appWindow.close();
  $("btn-folder").onclick = () => api.openDownloadFolder();

  await listen<SetupEvent>("setup", ({ payload }) => {
    // The footer belongs to the update of Siphon itself while that runs.
    if (updating) return;
    const percent = payload.percent === null ? "" : ` ${Math.floor(payload.percent)}%`;
    footStatus.textContent = payload.message + percent;
  });
  await listen<AppUpdateEvent>("app-update", ({ payload }) => onAppUpdateEvent(payload));
  await listen<DownloadEvent>("download", ({ payload }) => onDownloadEvent(payload));

  settings = await api.getSettings();
  appVersion = await api.appVersion();
  setupSettings();
  showSettings();
  startToolSetup();
  await restore();
  setupAppUpdate();
  void setupUninstall();

  fetchButton.onclick = submit;
  urlInput.oninput = resizeInput;
  urlInput.onkeydown = (e) => {
    // Enter submits; Shift+Enter adds another line.
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      submit();
    }
  };
  // Pasting looks the link up (or queues the batch) straight away.
  urlInput.onpaste = () =>
    setTimeout(() => {
      resizeInput();
      submit();
    });

  downloadButton.onclick = downloadFromCard;
  coverBox.onchange = () => {
    choice.cover = coverBox.checked;
  };

  clearButton.onclick = () => removeJobs(jobs.filter((j) => j.status === "done"));
  statsButton.onclick = askAboutStats;
  resumeAllButton.onclick = resumeAll;
  // Rows with something already downloaded are left alone, even when they are waiting too.
  removeWaitingButton.onclick = () => removeJobs(jobs.filter(neverStarted));
  tryNowButton.onclick = () => {
    pacer.resumeNow(performance.now());
    pump();
  };

  urlInput.focus();
}

void main();
