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
import { findLinks } from "./links";
import { createPacer, DEFAULT_PACE, isYouTubeRefusal, planStarts } from "./pace";
import type { PaceConfig } from "./pace";
import { isNoNetwork, RETRY_DELAYS_MS, retryDelay } from "./retry";
import { fileName, isVideoStats, STATS_FIELDS, statsRows } from "./stats";
import { fillThumb } from "./thumbs";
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

/** While YouTube downloads are being held back: how often to look whether the next may start. */
const PACE_CHECK_MS = 5000;

/** After this long without an answer, the window says that the site is slow. */
const SLOW_LOOKUP_MS = 8000;

/** After this long without new data, a running download is shown as reconnecting. */
const STALL_MS = 10_000;

/** How long removed rows can be brought back. */
const UNDO_MS = 8000;

/** How long closing may take to delete what removed downloads left behind. */
const CLOSE_PATIENCE_MS = 1500;

/** How long a failed lookup waits for a yt-dlp update that was under way. */
const UPDATE_PATIENCE_MS = 30_000;

/** What the backend answers for a lookup that was cancelled. */
const STOPPED = "Stopped";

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
  /** The lookup under way for this row, to stop it by. */
  lookup: string | null;
  /** The name of the download under way for this row, as the backend knows it. */
  run: string | null;
  /** Automatic restarts used up since the user last started this download. */
  autoRetries: number;
  /** Waiting in line, but not to be started before this moment (performance.now()). */
  retryAt: number;
  /** When data last arrived, to notice a download that has gone quiet. */
  lastData: number;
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
  /** The same for the part being downloaded right now. */
  downloadedPart: number;
  total: number | null;
  speed: number | null;
  eta: number | null;
  path: string | null;
  error: string | null;
  /** The error in yt-dlp's own words, for the tooltip. */
  rawError: string | null;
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
  /** Asked about the link in the paste box; the next such question replaces it. */
  pasted?: boolean;
  /** The row this question took the place of; saved with the list until it is answered. */
  link?: Pick<Job, "url" | "quality" | "format">;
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
const cardThumb = $("card-thumb");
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
const clearGroup = $("clear-group");
const clearButton = $<HTMLButtonElement>("btn-clear");
const clearMenu = $("clear-menu");
const undoBox = $("undo");
const undoText = $("undo-text");
const emptyState = $("empty");
const slowNote = $("slow-note");
const slowText = $("slow-text");
const tryNowButton = $<HTMLButtonElement>("btn-try-now");
const list = $("list");
const footStatus = $("foot-status");
const setupRetryButton = $<HTMLButtonElement>("btn-setup-retry");
const folderName = $("folder-name");
const viewMain = $("view-main");
const viewSettings = $("view-settings");
const viewChannel = $("view-channel");
const settingsButton = $("btn-settings");
const toolNote = $("tool-note");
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
/** The lookup for the paste box, while there is one. */
interface Reading {
  id: string;
  /** What is being read, so that asking for the same again does not start it over. */
  key: string;
  slowTimer: number;
}
let reading: Reading | null = null;
/** Channel pages being fetched, by lookup id. */
const channelLookups = new Set<string>();

/** Questions waiting for an answer; only the first is shown. */
const prompts: Prompt[] = [];

/** Whether yt-dlp, ffmpeg and Deno are there to be used. Until then links wait. */
let toolsState: "waiting" | "ready" | "failed" = "waiting";
/** Resolves once they are; rejects when they could not be fetched. */
let toolsReady: Promise<void> = Promise.resolve();
/** The check for newer tools, while it runs. Resolves to whether yt-dlp changed. */
let toolsUpdate: Promise<boolean> | null = null;
/** A routine check at start-up says nothing in the footer. */
let quietSetup = false;

/** What was taken off the list last, for as long as it can be brought back. */
let removed: { gone: Job[]; order: Job[]; timer: number } | null = null;

/** Starts the next download that is waiting to be tried again. */
let retryTimer: number | null = null;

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
/** The channel view was left for that question, and is gone back to after "Later". */
let channelWaiting = false;

// ---------------------------------------------------------------- helpers

function setStatus(message: string, isError = false) {
  statusLine.textContent = message;
  statusLine.classList.remove("reading");
  statusLine.classList.toggle("error", isError);
}

/**
 * What the footer says about the tools. It is remembered, because while
 * Siphon itself is being updated the footer belongs to that.
 */
let toolsFoot = { message: "", isError: false, hint: "", canRetry: false };

function footTools(message: string, isError = false, hint = "", canRetry = false) {
  toolsFoot = { message, isError, hint, canRetry };
  if (!updating) showToolsFoot();
}

function showToolsFoot() {
  setFoot(toolsFoot.message, toolsFoot.isError, toolsFoot.hint);
  setupRetryButton.hidden = !toolsFoot.canRetry;
}

/** Open the download folder, or say why that is not possible. The footer shows in every view. */
async function openFolder() {
  try {
    await api.openDownloadFolder();
    // An earlier try may have left its reason in the footer.
    if (!updating) showToolsFoot();
  } catch (e) {
    if (!updating) setFoot(errorText(e), true, errorText(e));
  }
}

/** Show a file in its folder. One that is not there any more is said to be gone, and the folder opens instead. */
async function reveal(path: string) {
  try {
    await revealItemInDir(path);
  } catch {
    setStatus("That file was moved or deleted", true);
    await openFolder();
  }
}

function setFoot(message: string, isError = false, hint = "") {
  footStatus.textContent = message;
  footStatus.title = hint;
  footStatus.classList.toggle("error", isError);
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

/** "1080p MP4", "MP3", "Thumbnail": what a download will produce. */
function outputLabel(quality: string, format: string): string {
  if (quality === "thumbnail") return "Thumbnail";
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
  pause: '<svg viewBox="0 0 16 16"><path d="M6 4v8M10 4v8" /></svg>',
  play: '<svg viewBox="0 0 16 16"><path d="M5.5 3.5l7 4.5-7 4.5z" /></svg>',
  retry: '<svg viewBox="0 0 16 16"><path d="M12.5 8a4.5 4.5 0 1 1-1.4-3.2M12.5 3v2.5H10" /></svg>',
  folder: '<svg viewBox="0 0 16 16"><path d="M1.5 4.5v8h13v-7h-6l-1.5-2h-5.5z" /></svg>',
  remove: '<svg viewBox="0 0 16 16"><path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5" /></svg>',
};

// ---------------------------------------------------------------- views

/**
 * Switch between the download list, the settings and the channel picker.
 * Nothing else sets the views' hidden flags or lights up the settings button.
 */
function showView(name: View) {
  if (name === "settings" && shownView !== "settings") behindSettings = shownView;
  if (name !== "settings") resetUninstall();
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

function showToolVersions(info: ToolsInfo, note = "") {
  toolNote.textContent = [`yt-dlp ${info.ytdlp}`, note].filter(Boolean).join(" · ");
  toolNote.title = `yt-dlp ${info.ytdlp}\nffmpeg ${info.ffmpeg}\nDeno ${info.deno}`;
}

/** Remember a tool update that is under way; see `read`. */
function watchToolUpdate(update: Promise<ToolsInfo>) {
  const watched: Promise<boolean> = update.then(
    (info) => info.notes.some((note) => note.startsWith("yt-dlp updated")),
    () => false,
  );
  toolsUpdate = watched;
  void watched.then(() => {
    if (toolsUpdate === watched) toolsUpdate = null;
  });
}

/**
 * On launch: install anything missing and update the tools. Links only wait
 * for this the first time, when there is nothing to read them with yet.
 */
function startToolSetup() {
  toolsState = "waiting";
  footTools("");
  toolsReady = setUpTools();
  // Whoever waits for the tools hears of a failure; here it is on the screen already.
  toolsReady.catch(() => undefined);
}

async function setUpTools() {
  const present = await api.toolsPresent().catch(() => false);
  quietSetup = present;
  const setup = api.initTools();
  watchToolUpdate(setup);
  const finished = setup.then(
    (info) => {
      showToolVersions(info);
      const trouble = info.notes.find((note) => note.startsWith("yt-dlp: "));
      footTools(trouble ? "yt-dlp could not be updated" : "", false, trouble ?? "");
    },
    (e) => {
      if (!present) toolsState = "failed";
      footTools(present ? "Tool check failed" : "Setup did not finish", true, errorText(e), true);
      throw new Error(`Setup did not finish: ${errorText(e)}`);
    },
  );
  if (present) finished.catch(() => undefined);
  else await finished;
  toolsState = "ready";
  pump();
}

/** Wait for the tools. After a failed setup, asking for them tries again. */
function tools(): Promise<void> {
  if (toolsState === "failed") startToolSetup();
  return toolsReady;
}

/**
 * Have yt-dlp read something. If that fails while a newer yt-dlp is being
 * fetched, the old one is the likeliest reason, so the new one gets a go.
 */
async function read<T>(work: () => Promise<T>, wanted: () => boolean): Promise<T> {
  await tools();
  if (!wanted()) throw STOPPED;
  const update = toolsUpdate;
  try {
    return await work();
  } catch (e) {
    const message = errorText(e);
    if (!update || message === STOPPED || isYouTubeRefusal(message)) throw e;
    const patience = new Promise<boolean>((done) => setTimeout(() => done(false), UPDATE_PATIENCE_MS));
    if (!(await Promise.race([update, patience])) || !wanted()) throw e;
    return work();
  }
}

/** "Check now" in the settings, for the tools. */
async function checkForToolUpdates() {
  // A function, because the answer can change while the check runs.
  const setupFailed = () => toolsState === "failed";
  const setUpAgain = async () => {
    startToolSetup();
    await toolsReady.catch(() => undefined);
  };
  if (setupFailed()) return setUpAgain();
  quietSetup = false;
  const check = api.checkUpdates();
  watchToolUpdate(check);
  try {
    const info = await check;
    showToolVersions(info, info.notes.length > 0 ? info.notes.join(" · ") : "up to date");
  } catch (e) {
    toolNote.textContent = errorText(e);
  }
  // The first setup may have failed while this check waited for it.
  if (setupFailed()) await setUpAgain();
  else if (toolsState === "ready") footTools("");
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
  if (options.front) promptBox.scrollIntoView({ block: "nearest" });
}

function renderPrompt() {
  const prompt = prompts[0];
  promptBox.hidden = !prompt;
  renderEmpty();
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
      if (prompt.link) persist();
    };
    promptButtons.append(button);
  }
}

/** Playlists are never downloaded without asking first. */
function askAboutPlaylist(playlist: PlaylistInfo, pasted = false, link?: Job) {
  const count = playlist.entries.length;
  if (count === 0) {
    setStatus(`"${playlist.title}" has no videos`, true);
    return;
  }
  if (pasted) {
    // The answer to what was just pasted, so it shows now; an earlier paste
    // that was never answered has been dropped by pasting something else.
    const older = prompts.findIndex((waiting) => waiting.pasted);
    if (older !== -1) prompts.splice(older, 1);
  }
  const target = batchTarget();
  const label = outputLabel(target.quality, target.format);
  ask(
    {
      text: `${playlist.title}: ${plural(count, "video")}, as ${label}`,
      pasted,
      link,
      actions: [
        {
          label: `Add ${count === 1 ? "it" : `all ${count}`}`,
          primary: true,
          run: () => {
            // The videos of one Instagram post share the post's numbers; other playlists have none to share.
            const added = addBatch(playlist.entries.map((e) => ({ url: e.url, title: e.title, stats: playlist.stats })));
            reportAdded(added, count, "video");
          },
        },
        { label: "Cancel", run: () => {} },
      ],
    },
    { front: pasted },
  );
}

/** Channels from the list that are being read; saved with it until they are open. */
const openingLinks = new Set<NonNullable<Prompt["link"]>>();

/** A channel among pasted links is never queued as it is; its videos are chosen in the channel view. */
function askAboutChannel(channel: ChannelRef, link: Job) {
  ask({
    link,
    text: `${channel.url.replace(/^https:\/\/www\./, "")} is a channel`,
    actions: [
      {
        label: "Choose videos",
        primary: true,
        run: () => {
          openingLinks.add(link);
          void openChannel(channel.url, channel.tab).then((opened) => {
            openingLinks.delete(link);
            // The link is in neither the list nor the paste box any more. If
            // the channel could not be read, or another lookup took over,
            // the question comes back so that it is not lost.
            if (!opened) askAboutChannel(channel, link);
            persist();
          });
        },
      },
      { label: "Skip", run: () => {} },
    ],
  });
}

// ---------------------------------------------------------------- pasted links

/** What was in the box when it was last acted on, until it is changed by hand. */
let submitted: string | null = null;

/** Handle whatever is in the box: one link opens the card, several go straight to the list. */
function submit() {
  if (urlInput.value.trim() === "") return;
  submitted = urlInput.value;
  const { links, linesWithout } = findLinks(urlInput.value);
  if (links.length === 1) {
    // Whatever else was copied along with it, such as the video's title, does not matter.
    void lookUp(links[0]);
    return;
  }
  stopReading();
  if (links.length === 0) {
    setStatus("No link in there", true);
    return;
  }
  hideCard();
  const added = addBatch(links.map((url) => ({ url, title: null })));
  reportAdded(added, links.length, "link", linesWithout);
  clearInput();
}

/**
 * Pasting acts straight away. A link that was dealt with but is still in the
 * box is replaced; only text the user is writing themselves is added to.
 */
function onPaste(e: ClipboardEvent) {
  const inBox = e.target === urlInput;
  if (shownView !== "main" || (!inBox && e.target instanceof HTMLInputElement)) return;
  const text = e.clipboardData?.getData("text") ?? "";
  if (text.trim() === "") return;
  e.preventDefault();
  if (!inBox || urlInput.value.trim() === "" || urlInput.value === submitted) {
    urlInput.value = text.trim();
  } else {
    const before = urlInput.value.slice(0, urlInput.selectionStart);
    // Never glue two links together.
    const gap = /\S$/.test(before) && findLinks(text).links.length > 0 ? "\n" : "";
    urlInput.setRangeText(gap + text, urlInput.selectionStart, urlInput.selectionEnd, "end");
  }
  urlInput.focus();
  resizeInput();
  submit();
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
  const notes: string[] = [];
  if (added > 0) notes.push(`Added ${plural(added, noun)} as ${outputLabel(target.quality, target.format)}`);
  if (offered > added) notes.push(added === 0 ? "Already in the list" : `${offered - added} already in the list`);
  if (linesWithoutLink > 0) notes.push(`${plural(linesWithoutLink, "line")} had no link`);
  setStatus(notes.join(" · "));
}

/** Begin a lookup for the paste box; one that was still running is stopped. */
function startReading(key: string, what: string): Reading {
  stopReading();
  hideCard();
  // Another channel may take the place of the one that was open.
  channelWaiting = false;
  const show = (message: string) => {
    setStatus(message);
    statusLine.classList.add("reading");
  };
  const mine: Reading = {
    id: crypto.randomUUID(),
    key,
    slowTimer: window.setTimeout(() => show("Slow to answer, still trying…"), SLOW_LOOKUP_MS),
  };
  reading = mine;
  show(`Reading ${what}…`);
  fetchButton.textContent = "Cancel";
  return mine;
}

/** That lookup is over. False when it had been stopped or overtaken already. */
function endReading(mine: Reading): boolean {
  if (reading !== mine) return false;
  window.clearTimeout(mine.slowTimer);
  reading = null;
  setStatus("");
  fetchButton.textContent = "Fetch";
  return true;
}

function stopReading() {
  const mine = reading;
  if (!mine) return;
  endReading(mine);
  void api.cancelLookup(mine.id);
  stopChannelLookups();
}

function stopChannelLookups() {
  for (const id of channelLookups) void api.cancelLookup(id);
  channelLookups.clear();
}

async function lookUp(url: string, wholePlaylist = false) {
  const key = `${wholePlaylist ? "playlist" : "link"} ${url}`;
  // Enter after pasting asks for what is being read already.
  if (reading?.key === key) return;
  const mine = startReading(key, wholePlaylist ? "playlist" : "link");
  try {
    const result = await read(
      () => api.analyze(mine.id, url, wholePlaylist),
      () => reading === mine,
    );
    if (!endReading(mine)) return;
    if (result.kind === "channel") {
      void openChannel(result.url, result.tab, key);
    } else if (result.kind === "playlist") {
      askAboutPlaylist(result, true);
      clearInput();
    } else if (cardQualityList(result).length === 0) {
      setStatus("Nothing to download at that link", true);
    } else {
      showCard(result, url);
    }
  } catch (e) {
    if (endReading(mine)) setStatus(explain(errorText(e), isYouTubeAddress(url)), true);
  }
}

function clearInput() {
  urlInput.value = "";
  submitted = null;
  resizeInput();
}

/** Grow the box to fit the pasted lines, up to the CSS maximum. */
function resizeInput() {
  urlInput.style.height = "auto";
  urlInput.style.height = `${urlInput.scrollHeight}px`;
}

/** The quiet drawing in the middle, for as long as there is nothing else to see. */
function renderEmpty() {
  emptyState.hidden = jobs.length > 0 || prompts.length > 0 || !card.hidden;
}

// ---------------------------------------------------------------- channel view

/** The channel view (channel.ts) reaches the rest of the window only through these. */
const picker = createChannelPicker({
  targetLabel: () => {
    const target = batchTarget();
    return outputLabel(target.quality, target.format);
  },
  list: async (url, tab, start) => {
    const id = crypto.randomUUID();
    channelLookups.add(id);
    try {
      return await read(
        () => api.listChannel(id, url, tab, start),
        () => channelLookups.has(id),
      );
    } catch (e) {
      // Channels are YouTube's; the view shows the message as it gets it.
      throw new Error(explain(errorText(e), true));
    } finally {
      channelLookups.delete(id);
    }
  },
  inList: (videoId) => {
    const target = batchTarget();
    return jobs.some((j) => j.videoId === videoId && j.quality === target.quality && j.format === target.format);
  },
  add: (items) => {
    stopChannelLookups();
    const added = addBatch(items);
    showView("main");
    reportAdded(added, items.length, "video");
  },
  close: () => {
    stopChannelLookups();
    showView("main");
  },
});

/**
 * Read a channel's first page, and only then leave the main view. A
 * mistyped channel link pasted on its own therefore ends like any other
 * failed lookup: the reason under the paste box and the link still in it.
 * Resolves to whether the channel view was opened.
 */
async function openChannel(url: string, tab: ChannelTab, key = `channel ${url}`): Promise<boolean> {
  const mine = startReading(key, "channel");
  try {
    await picker.load(url, tab);
    // Stopped, or overtaken by a newer lookup.
    if (!endReading(mine)) return false;
    clearInput();
    // Settings were opened in the meantime: leave them in front, with the channel waiting behind.
    if (shownView === "settings") behindSettings = "channel";
    else showView("channel");
    return true;
  } catch (e) {
    if (endReading(mine)) setStatus(errorText(e), true);
    return false;
  }
}

// ---------------------------------------------------------------- video card

function hideCard() {
  current = null;
  card.hidden = true;
  renderEmpty();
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
  cardTitle.title = info.title;
  cardMeta.textContent = info.uploader ?? "";
  fillThumb(cardThumb, info.url, youtubeId(info.url), info.duration ? formatDuration(info.duration) : "");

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
  renderEmpty();

  // A video opened from inside a playlist: offer the rest, but only on request.
  const playlistButton = $<HTMLButtonElement>("btn-playlist");
  playlistButton.hidden = !/[?&]list=/.test(pastedUrl);
  playlistButton.onclick = () => lookUp(pastedUrl, true);
}

/**
 * What the current choice would download, or why it can't be done.
 * Nothing is ever switched to another format behind the user's back.
 */
function describeChoice(info: VideoInfo): { detail: string; hint?: string; approxBytes: number | null; problem?: string } {
  const size = (bytes: number | null) => (bytes ? `≈ ${formatBytes(bytes)}` : "size unknown");
  if (choice.quality === "thumbnail") return { detail: "JPG", approxBytes: null };
  if (choice.quality === "audio") {
    const bytes = info.audio[choice.audioFormat];
    return { detail: size(bytes), approxBytes: bytes };
  }

  const format = choice.videoFormat;
  const option = info.video[format].find((o) => o.quality === choice.quality);
  if (option) {
    return { detail: size(option.approxBytes), hint: option.detail, approxBytes: option.approxBytes };
  }
  const others = VIDEO_FORMATS.filter(
    (f) => f !== format && info.video[f].some((o) => o.quality === choice.quality),
  ).map(formatName);
  const quality = qualityLabel(choice.quality);
  return {
    detail: "",
    approxBytes: null,
    problem: `${quality} isn't available as ${formatName(format)}. Try ${others.join(" or ")}.`,
  };
}

function renderCard() {
  const info = current;
  if (!info) return;
  const isVideo = choice.quality !== "audio" && choice.quality !== "thumbnail";

  // Row 1: resolutions, audio, thumbnail.
  cardQualities.replaceChildren();
  for (const quality of cardQualityList(info)) {
    const label = quality === "audio" ? "Audio" : quality === "thumbnail" ? "Thumbnail" : qualityLabel(quality);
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
  coverLabel.title = coverPossible ? "Put the thumbnail on the file as its cover" : "WebM can't hold a cover";
  coverBox.disabled = !coverPossible;
  if (!coverPossible) choice.cover = false;
  coverBox.checked = choice.cover;

  const result = describeChoice(info);
  cardDetail.textContent = result.problem ?? result.detail;
  cardDetail.title = result.hint ?? "";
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
  const cover = choice.cover && choice.quality !== "audio" && choice.quality !== "thumbnail";
  const videoId = youtubeId(info.url);
  const same = jobs.find(
    (j) =>
      (videoId !== null ? j.videoId === videoId : j.url === info.url) &&
      j.quality === choice.quality &&
      j.format === format &&
      j.cover === cover &&
      j.status !== "done",
  );
  hideCard();
  clearInput();
  urlInput.focus();
  if (same) {
    // Twice at once, the two would share one work folder.
    setStatus("Already in the list");
    if (same.status === "stopped" || same.status === "failed") resumeJob(same);
    rows.get(same.id)?.scrollIntoView({ block: "nearest" });
    return;
  }
  setStatus("");
  const job = newJob(info.url, info.title, choice.quality, format);
  job.cover = cover;
  job.approxBytes = result.approxBytes;
  job.stats = info.stats;
  jobs.push(job);
  renderJob(job);
  persist();
  pump();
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
    lookup: null,
    run: null,
    autoRetries: 0,
    retryAt: 0,
    lastData: 0,
    started: false,
    percent: null,
    earlierBytes: 0,
    stageBytes: 0,
    downloaded: null,
    downloadedPart: 0,
    total: null,
    speed: null,
    eta: null,
    path: null,
    error: null,
    rawError: null,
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
  // Siphon is about to close for its update, or has nothing to download with
  // yet; what waits is kept with the list.
  if (updating || toolsState !== "ready") {
    renderSummary();
    return;
  }
  const now = performance.now();
  const running = jobs.filter((j) => j.status === "running").length;
  const queued = jobs
    .filter((j) => j.status === "queued" && j.retryAt <= now)
    .map((j) => ({ id: j.id, youtube: j.videoId !== null }));
  const plan = planStarts(queued, running, MAX_ACTIVE, pacer, now);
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
  if (retryTimer !== null) window.clearTimeout(retryTimer);
  const next = Math.min(...jobs.filter((j) => j.status === "queued" && j.retryAt > now).map((j) => j.retryAt));
  retryTimer = Number.isFinite(next) ? window.setTimeout(pump, next - now + 50) : null;
  renderSummary();
}

function failJob(job: Job, message: string, raw = message) {
  job.status = "failed";
  job.error = message;
  job.rawError = raw;
}

/**
 * One place decides what a failure means, whether the link could not be read
 * or the download broke off. One failure never stops the rest of the list.
 */
function afterFailure(job: Job, message: string) {
  const delay = retryDelay(message, job.autoRetries);
  if (wasRefused(job, message)) {
    // Before the automatic retry below: a retry into a refusal only makes it last longer.
    waitOutRefusal(job);
  } else if (isNoNetwork(message) && !navigator.onLine) {
    // Not the download's fault, so it costs no try; `online` below wakes it up sooner.
    job.status = "queued";
    job.retryAt = performance.now() + RETRY_DELAYS_MS[RETRY_DELAYS_MS.length - 1];
  } else if (delay !== null) {
    // It continues from what it already has.
    job.autoRetries++;
    job.status = "queued";
    job.retryAt = performance.now() + delay;
  } else {
    failJob(job, explain(message, isYouTubeAddress(job.url)), message);
  }
}

/** Show, save and carry on after a row has changed. */
function settle(job: Job) {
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
    if (!info.hasAudio) return "No audio at that link";
    job.approxBytes = info.audio[job.format as AudioFormat] ?? null;
    return null;
  }

  const format = job.format as VideoFormat;
  const options = info.video[format];
  if (options.length === 0) {
    const others = VIDEO_FORMATS.filter((f) => info.video[f].length > 0).map(formatName);
    return others.length > 0
      ? `Not available as ${formatName(format)}, only as ${others.join(" or ")}`
      : "Nothing to download at that link";
  }
  const picked = pickQuality(options, job.quality)!;
  job.approxBytes = picked.approxBytes;
  // Say so when the format, not the video, is what limits the resolution.
  const wantedExists = info.video.mkv.some((o) => o.quality === job.quality);
  if (picked.quality !== job.quality && wantedExists) {
    job.note = `only ${picked.label} as ${formatName(format)}`;
  }
  return null;
}

async function startJob(job: Job) {
  const attempt = ++job.attempt;
  // The backend knows each attempt by a name of its own, so that what an
  // earlier one still reports is never taken for news of this one.
  const run = `${job.id}:${attempt}`;
  /** False once this attempt was stopped, removed or restarted while we waited. */
  const stillCurrent = () => job.attempt === attempt && job.status === "running" && jobs.includes(job);

  job.status = "running";
  job.stage = "starting";
  job.launched = false;
  job.earlierBytes = 0;
  job.stageBytes = 0;
  job.error = null;
  job.rawError = null;
  job.lookup = null;
  job.run = null;
  job.retryAt = 0;
  job.speed = null;
  job.eta = null;
  renderJob(job);

  try {
    // Links added in bulk still need their title and size looked up.
    if (!job.resolved) {
      job.stage = "reading link";
      job.lookup = run;
      renderJob(job);
      const info = await read(() => api.analyze(run, job.url), stillCurrent);
      if (!stillCurrent()) return;
      job.lookup = null;
      if (info.kind === "playlist") {
        removeJobs([job], false);
        askAboutPlaylist(info, false, job);
        persist();
        pump();
        return;
      }
      if (info.kind === "channel") {
        removeJobs([job], false);
        askAboutChannel(info, job);
        persist();
        pump();
        return;
      }
      const problem = resolveBatchJob(job, info);
      if (problem) {
        failJob(job, problem);
        settle(job);
        return;
      }
      job.resolved = true;
      job.stage = "starting";
      renderJob(job);
      persist();
    }

    job.run = run;
    await api.startDownload({
      id: run,
      url: job.url,
      quality: job.quality,
      format: job.format,
      cover: job.cover,
      approxBytes: job.approxBytes,
    });
    if (!stillCurrent()) {
      // Stopped in the instant before yt-dlp launched: stop it for real now.
      void api.cancelDownload(run);
      return;
    }
    job.launched = true;

    renderJob(job);
  } catch (e) {
    if (!stillCurrent()) return;
    afterFailure(job, errorText(e));
    settle(job);
  }
}

/** End whatever runs for a row that has not been handed to yt-dlp yet, or that is leaving the list. */
function halt(job: Job) {
  if (job.status !== "running") return;
  if (job.launched && job.run) void api.cancelDownload(job.run);
  else if (job.lookup) void api.cancelLookup(job.lookup);
}

function stopJob(job: Job) {
  if (job.status !== "queued" && job.status !== "running") return;
  halt(job);
  // The "finished" event that follows marks a real download as stopped.
  if (job.status === "running" && job.launched) {
    job.stage = "pausing";
    renderJob(job);
    return;
  }
  job.run = null;
  job.status = "stopped";
  settle(job);
}

function resumeJob(job: Job) {
  job.autoRetries = 0;
  job.retryAt = 0;
  job.status = "queued";
  settle(job);
}

/** Take rows off the list in one go. Whatever runs for them is stopped, and for a while they can come back. */
function removeJobs(gone: Job[], canUndo = true) {
  if (gone.length === 0) return;
  const order = jobs;
  const leaving = new Set(gone);
  jobs = jobs.filter((j) => !leaving.has(j));
  for (const job of gone) {
    halt(job);
    rows.get(job.id)?.remove();
    rows.delete(job.id);
  }
  if (canUndo) offerUndo(gone, order);
  persist();
  // A place may have come free.
  pump();
}

function offerUndo(gone: Job[], order: Job[]) {
  void forgetRemoved(gone);
  removed = { gone, order, timer: window.setTimeout(() => void forgetRemoved(), UNDO_MS) };
  undoText.textContent = gone.length === 1 ? "Removed" : `Removed ${gone.length}`;
  undoBox.hidden = false;
}

/**
 * The rows are gone for good now, and with them what they had on disk.
 * `leaving` are rows that take their place and can still come back.
 */
async function forgetRemoved(leaving: Job[] = []): Promise<void> {
  if (!removed) return;
  const { gone } = removed;
  clearUndo();
  const partial = gone.filter(
    (job) =>
      job.status !== "done" &&
      // The same download may have been added again since.
      ![...jobs, ...leaving].some((j) => sameDownload(j, job)),
  );
  if (partial.length === 0) return;
  await api
    .discardPartials(partial.map(({ url, quality, format, cover }) => ({ url, quality, format, cover })))
    .catch(() => undefined);
}

/** Two rows that would write the same file, and share what is on disk already. */
function sameDownload(a: Job, b: Job): boolean {
  return a.url === b.url && a.quality === b.quality && a.format === b.format && a.cover === b.cover;
}

function clearUndo() {
  if (removed) window.clearTimeout(removed.timer);
  removed = null;
  undoBox.hidden = true;
}

/** Put the rows that were removed last back where they were. */
function undoRemove() {
  if (!removed) return;
  const { order } = removed;
  // One that was added again in the meantime is back already.
  const gone = removed.gone.filter(
    (job) => job.status === "done" || !jobs.some((j) => j.status !== "done" && sameDownload(j, job)),
  );
  clearUndo();
  for (const job of gone) {
    if (job.status !== "running") continue;
    // Its earlier run is still being stopped, and is not listened to any more.
    job.run = null;
    job.attempt++;
    job.launched = false;
    job.status = "queued";
  }
  const back = new Set(gone);
  const listed = new Set(jobs);
  const before = new Set(order);
  jobs = [
    ...order.filter((j) => back.has(j) || listed.has(j)),
    // Added since.
    ...jobs.filter((j) => !before.has(j)),
  ];
  for (const job of gone) renderJob(job);
  for (const job of jobs) list.append(rows.get(job.id)!);
  persist();
  pump();
}

/** A row that has nothing downloaded yet: waiting in line, or stopped before it got anywhere. */
function neverStarted(job: Job): boolean {
  return (job.status === "queued" || job.status === "stopped") && !job.started;
}

/** Everything stopped or failed goes back in line, saved and started once. */
function resumeAll() {
  for (const job of jobs) {
    if (job.status !== "stopped" && job.status !== "failed") continue;
    job.autoRetries = 0;
    job.retryAt = 0;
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
  const stageBefore = job.stage;
  const wasDownloading = DOWNLOADING.includes(job.stage);
  if (wasDownloading && event.stage !== job.stage) {
    job.earlierBytes += job.stageBytes;
  }
  job.stage = event.stage;
  job.speed = event.speed;
  job.eta = event.eta;
  if (event.downloaded === null) return;
  // yt-dlp also reports in while it is only waiting; what counts is that the figure moves.
  if (event.stage !== stageBefore || event.downloaded !== job.downloadedPart) job.lastData = performance.now();
  job.downloadedPart = event.downloaded;
  if (!job.started) {
    // Saved once, right away: "not started" must not cover this row after a restart.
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
  const job = jobs.find((j) => j.run === event.id);
  if (!job) return;

  // Pausing takes a moment; what still trickles in meanwhile is not worth showing.
  if (event.type !== "finished" && job.stage === "pausing") return;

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
    } else {
      afterFailure(job, event.error ?? "Download failed");
    }
    settle(job);
    return;
  }
  renderJob(job);
}

// ---------------------------------------------------------------- rendering

/** The stages in which data is coming in. */
const DOWNLOADING = ["video", "audio", "download"];

function isStalled(job: Job): boolean {
  return (
    job.status === "running" && DOWNLOADING.includes(job.stage) && performance.now() - job.lastData > STALL_MS
  );
}

function createRow(job: Job): HTMLElement {
  const row = document.createElement("div");
  row.innerHTML = `
    <div class="thumb"></div>
    <div class="row-text">
      <div class="row-title"></div>
      <div class="row-sub"><span></span><span></span></div>
      <div class="bar"><div class="bar-fill"></div></div>
    </div>
    <div class="row-buttons">
      <button class="icon-btn row-action"></button>
      <button class="icon-btn danger row-remove">${ICONS.remove}</button>
    </div>`;
  fillThumb(row.querySelector<HTMLElement>(".thumb")!, job.url, job.videoId);
  row.querySelector<HTMLElement>(".row-action")!.onclick = () => onRowAction(job);
  row.querySelector<HTMLElement>(".row-remove")!.onclick = () => removeJobs([job]);
  rows.set(job.id, row);
  list.append(row);
  return row;
}

function onRowAction(job: Job) {
  if (job.status === "running" || job.status === "queued") stopJob(job);
  else if (job.status === "done") {
    if (job.path) void reveal(job.path);
    else void openFolder();
  } else resumeJob(job);
}

/** "45% of 300 MB", or whatever part of it is known. */
function amount(job: Job): string {
  const percent = job.percent === null ? "" : `${Math.floor(job.percent)}%`;
  if (job.downloaded === null) return percent;
  return job.total ? `${percent} of ${formatBytes(job.total)}` : formatBytes(job.downloaded);
}

/** Left and right halves of the small grey line under the title. */
function describe(job: Job): [string, string] {
  const output = outputLabel(job.quality, job.format);
  const join = (...parts: (string | null)[]) => parts.filter(Boolean).join(" · ");
  switch (job.status) {
    case "queued":
      return [join(output, job.retryAt > performance.now() ? "trying again soon" : "waiting"), amount(job)];
    case "stopped":
      return [join(output, "paused"), amount(job)];
    case "failed":
      return [job.error ?? "Download failed", ""];
    case "done":
      return [join(output, job.total ? formatBytes(job.total) : null, job.note), ""];
    case "running": {
      if (!DOWNLOADING.includes(job.stage)) return [join(output, `${job.stage}…`), ""];
      if (isStalled(job)) return [join(output, "reconnecting…"), amount(job)];
      const speed = job.speed ? formatSpeed(job.speed) : null;
      const left = job.eta !== null && job.speed ? `${formatEta(job.eta)} left` : null;
      return [join(output, speed, left), amount(job)];
    }
  }
}

function renderJob(job: Job) {
  const row = rows.get(job.id) ?? createRow(job);
  // Steps with no measurable progress have a pulsing bar.
  const busy = job.status === "running" && (!DOWNLOADING.includes(job.stage) || isStalled(job));
  row.className = `row ${job.status}${busy ? " busy" : ""}`;

  const title = row.querySelector<HTMLElement>(".row-title")!;
  if (title.textContent !== job.title) {
    title.textContent = job.title;
    title.title = job.title;
  }

  const [left, right] = describe(job);
  const sub = row.querySelectorAll<HTMLElement>(".row-sub span");
  sub[0].textContent = left;
  sub[0].title = job.status === "failed" ? (job.rawError ?? left) : "";
  sub[1].textContent = right;

  const underway = job.status === "queued" || job.status === "stopped";
  row.querySelector<HTMLElement>(".bar")!.hidden = job.status !== "running" && !(underway && job.percent !== null);
  row.querySelector<HTMLElement>(".bar-fill")!.style.width = `${job.percent ?? 0}%`;

  const action = row.querySelector<HTMLButtonElement>(".row-action")!;
  const [icon, tip] =
    job.status === "running" || job.status === "queued"
      ? [ICONS.pause, "Pause"]
      : job.status === "done"
        ? [ICONS.folder, "Show in folder"]
        : job.status === "failed"
          ? [ICONS.retry, "Try again"]
          : [ICONS.play, "Resume"];
  if (action.title !== tip) {
    action.innerHTML = icon;
    action.title = tip;
    action.setAttribute("aria-label", tip);
  }
  const trash = row.querySelector<HTMLButtonElement>(".row-remove")!;
  const trashTip = job.status === "done" ? "Remove from list (the file stays)" : "Remove from list";
  trash.title = trashTip;
  trash.setAttribute("aria-label", trashTip);
  renderSummary();
}

/** The rows the "Clear" menu can take away, by what they are. Never one that is running. */
function clearGroups(): { label: string; jobs: Job[] }[] {
  const groups = [
    { label: "Finished", jobs: jobs.filter((j) => j.status === "done") },
    { label: "Failed", jobs: jobs.filter((j) => j.status === "failed") },
    { label: "Not started", jobs: jobs.filter(neverStarted) },
  ].filter((group) => group.jobs.length > 0);
  const all = jobs.filter((j) => j.status !== "running");
  if (all.length > Math.max(0, ...groups.map((group) => group.jobs.length))) groups.push({ label: "Everything", jobs: all });
  return groups;
}

function toggleClearMenu(open = clearMenu.hidden) {
  clearMenu.hidden = !open;
  clearButton.setAttribute("aria-expanded", String(open));
  if (!open) return;
  clearMenu.replaceChildren();
  for (const group of clearGroups()) {
    const item = document.createElement("button");
    item.className = "danger";
    item.setAttribute("role", "menuitem");
    const label = document.createElement("span");
    label.textContent = group.label;
    const count = document.createElement("span");
    count.textContent = String(group.jobs.length);
    item.append(label, count);
    item.onclick = () => {
      toggleClearMenu(false);
      // What was counted when the menu opened, less anything that has started since.
      removeJobs(group.jobs.filter((job) => jobs.includes(job) && job.status !== "running"));
    };
    clearMenu.append(item);
  }
  clearMenu.scrollIntoView({ block: "nearest" });
}

/**
 * The head of the list: the one-line tally ("2 running · 5 waiting · 3 done · 1 failed"),
 * the buttons that apply right now, and the note about slowed YouTube downloads.
 */
function renderSummary() {
  downloadsSection.hidden = jobs.length === 0;
  const count = (status: JobStatus) => jobs.filter((j) => j.status === status).length;
  const parts: string[] = [];
  const add = (n: number, word: string) => n > 0 && parts.push(`${n} ${word}`);
  add(count("running"), "running");
  add(count("queued"), "waiting");
  add(count("stopped"), "paused");
  add(count("done"), "done");
  add(count("failed"), "failed");
  summary.textContent = parts.join(" · ");
  statsButton.hidden = count("done") === 0;
  // Only when it saves more than one click.
  resumeAllButton.hidden = count("stopped") + count("failed") < 2;
  clearGroup.hidden = jobs.every((j) => j.status === "running");
  if (clearGroup.hidden) toggleClearMenu(false);
  renderEmpty();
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
  let hint = "";
  if (held) {
    text =
      "until" in hold
        ? `YouTube asked for a break · continues at ${clockTime(hold.until - now)}`
        : "YouTube still refuses this connection";
  } else {
    // Shown from the moment a big batch is added, not only once the free slots are used up.
    const free = pacer.available(now);
    if (waiting > free) {
      const minutes = Math.max(1, Math.ceil(((waiting - free) * pace.refillMs) / 60_000));
      text = `Slowed down for YouTube · about ${minutes} min`;
      hint = "Big batches start about two a minute, so that YouTube doesn't block you";
    }
  }
  slowNote.title = hint;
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

  let text = `Save stats of ${plural(lines.length, "video")}`;
  if (files !== lines.length) text += ` (${plural(files, "file")})`;
  if (earlier > 0) text += ` · ${earlier} saved before`;
  if (unfinished > 0) text += ` · ${unfinished} unfinished, left out`;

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
        { label: "Text file", enabled: somethingTicked, run: saveAs(["txt"]) },
        { label: "Excel (CSV)", enabled: somethingTicked, run: saveAs(["csv"]) },
        { label: "Both", enabled: somethingTicked, run: saveAs(["txt", "csv"]) },
        {
          label: "Cancel",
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
        ? `${CHOICE_NOT_KEPT} what you ticked: ${reason}`
        : `${CHOICE_NOT_KEPT} your earlier choice: ${reason}`,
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
  const links = document.createElement("div");
  links.className = "tick-links";
  links.append(link("All", setAll(true)), link("None", setAll(false)));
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

    let text = `Saved ${saved.files.map(fileName).join(" and ")}`;
    if (saved.skipped > 0) text += ` · ${plural(saved.skipped, "row")} could not be written`;
    // Exactly the downloads that went into the file. "clear finished" would
    // also take those that finished since and are in no stats file yet.
    const stillListed = () => snapshot.filter((job) => jobs.includes(job));
    const actions: PromptAction[] = [];
    if (saved.files.length > 0) {
      actions.push({ label: "Show in folder", keep: true, run: () => void reveal(saved.files[0]) });
    }
    if (stillListed().length > 0) {
      actions.push({
        label: `Clear these ${stillListed().length}`,
        run: () => removeJobs(stillListed()),
      });
    }
    actions.push({ label: "OK", run: () => {} });
    // A note rather than a question: a playlist or channel question that comes up later takes its place.
    ask({ text, actions, passive: true }, { front: true });
  } catch (e) {
    const reason = errorText(e).replace(/[.\s]+$/, "");
    setStatus(`${STATS_FAILED} ${reason}`, true);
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
  // A playlist or channel whose question is still open comes back as a
  // paused row; resuming that asks again.
  [...prompts.map((prompt) => prompt.link), ...openingLinks].forEach((link, i) => {
    if (!link) return;
    const { url, quality, format } = link;
    unfinished.push({ url, title: url, quality, format, resolved: false, status: "stopped", n: jobs.length + i });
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
    // Only the note about the resolution; earlier versions kept passing remarks here too.
    job.note = typeof item.note === "string" && /^only |not available/.test(item.note) ? item.note : null;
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
  appCheckButton.textContent = appUpdate ? "Update…" : "Check now";
  appCheckButton.disabled = updating || checkingApp || checkingTools;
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
  // The question is asked in the main view; what was ticked in a channel must not be lost over it.
  if (shownView === "channel" || (shownView === "settings" && behindSettings === "channel")) channelWaiting = true;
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

  const install: PromptAction = portable
    ? {
        label: "Open download page",
        primary: true,
        run: () => {
          closeUpdatePrompt();
          backToChannel();
          api.openReleasesPage().catch((e) => setStatus(errorText(e), true));
        },
      }
    : {
        label: "Update now",
        primary: true,
        enabled: () => runningDownloads() === 0,
        run: () => {
          closeUpdatePrompt();
          void installAppUpdate();
        },
      };
  const prompt: Prompt = {
    text: updateQuestion(update, portable),
    extra,
    actions: [
      install,
      {
        label: "Later",
        run: () => {
          closeUpdatePrompt();
          backToChannel();
        },
      },
    ],
  };
  updatePrompt = prompt;
  updateWait = wait;
  showUpdateWait();
  ask(prompt, { front: true });
}

/** Back to the channel that was open before the update question; says whether there was one. */
function backToChannel(): boolean {
  const waiting = channelWaiting && !reading;
  channelWaiting = false;
  if (!waiting) return false;
  if (shownView === "settings") behindSettings = "channel";
  else showView("channel");
  return true;
}

function closeUpdatePrompt() {
  updatePrompt = null;
  updateWait = null;
}

/** Write what the update waits for into its question; says whether that changed. */
function showUpdateWait(): boolean {
  if (!updatePrompt || !updateWait) return false;
  const blocker = (portable ? null : updateBlocker(runningDownloads())) ?? "";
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
  setupRetryButton.hidden = true;
  setFoot("Downloading update…");
  setStatus("");
  try {
    // Installing ends Siphon, and with it the way to undo.
    await forgetRemoved();
    // Whatever is still waiting in the list comes back after the restart.
    await persist();
    await api.installAppUpdate();
  } catch (e) {
    updating = false;
    renderAppUpdate();
    showToolsFoot();
    const message = `Could not update Siphon: ${errorText(e)}`;
    // The line under the paste box does not show in the channel view.
    if (backToChannel()) setFoot(message, true, message);
    else setStatus(message, true);
    // Downloads that were held back for the update go on.
    pump();
  }
}

function onAppUpdateEvent(event: AppUpdateEvent) {
  if (!updating) return;
  if (event.type === "installing") {
    setFoot("Installing update…");
    return;
  }
  const percent = event.total ? ` ${Math.floor((event.downloaded / event.total) * 100)}%` : "…";
  setFoot(`Downloading update${percent}`);
}

/** The copy from the ZIP file: a new version is fetched and put in place by hand. */
let portable = false;

/** True while "Check now" is looking for newer tools. */
let checkingTools = false;

/** "Check now": Siphon and its tools in one go. */
async function checkEverything() {
  checkingTools = true;
  renderAppUpdate();
  await Promise.all([lookForAppUpdate(true), checkForToolUpdates()]);
  checkingTools = false;
  appCheckButton.disabled = updating;
}

function setupAppUpdate() {
  renderAppUpdate();
  void api.isPortable().then((yes) => (portable = yes), () => undefined);
  appUpdateButton.onclick = askAboutUpdate;
  // Once a newer version is known, the button in the settings leads to the same question.
  appCheckButton.onclick = () => (appUpdate ? askAboutUpdate() : void checkEverything());
  // A little after start-up, so the window is drawn first; then once a day
  // for a window that is left open.
  window.setTimeout(() => void lookForAppUpdate(false), FIRST_CHECK_MS);
  window.setInterval(() => void lookForAppUpdate(false), RECHECK_MS);
}

// ---------------------------------------------------------------- uninstall

const uninstallButton = $<HTMLButtonElement>("btn-uninstall");

/** The first press asks, in place; the second opens the uninstaller, which asks once more. */
function onUninstallButton() {
  if (uninstallButton.classList.contains("sure")) {
    void openUninstaller();
    return;
  }
  uninstallButton.classList.add("sure");
  uninstallButton.textContent = "Uninstall now";
  $("uninstall-note").hidden = false;
  $("btn-uninstall-cancel").hidden = false;
}

function resetUninstall() {
  uninstallButton.classList.remove("sure");
  uninstallButton.textContent = "Uninstall";
  $("uninstall-note").hidden = true;
  $("btn-uninstall-cancel").hidden = true;
}

async function openUninstaller() {
  try {
    await persist();
    await api.uninstallApp();
  } catch (e) {
    showSettingsError(errorText(e));
  }
}

/** Only there for an installed copy: one built from the source has no uninstaller. */
async function setupUninstall() {
  uninstallButton.onclick = onUninstallButton;
  $("btn-uninstall-cancel").onclick = resetUninstall;
  $("uninstall-row").hidden = !(await api.canUninstall().catch(() => false));
}

/** What went wrong in the settings is said there, not behind them. */
function showSettingsError(message: string) {
  $("settings-error").textContent = message;
}

/** One line about the chosen browser: what it is for, what it means, or why it may not work. */
function cookiesNote(browser: string): string {
  if (browser === "off") return "Only for videos that need you signed in";
  if (browser === "firefox") return "Downloads run under your account";
  return `${browser.charAt(0).toUpperCase()}${browser.slice(1)} locks its cookies on Windows; Firefox works better`;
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
  const note = $("cookies-note");
  note.textContent = cookiesNote(settings.cookiesBrowser);
  note.classList.toggle("on", settings.cookiesBrowser !== "off");
  folderName.textContent = folderLabel(settings.downloadDir);
}

async function updateSettings(change: Partial<Settings>) {
  settings = { ...settings, ...change };
  showSettings();
  try {
    await api.saveSettings(settings);
    showSettingsError("");
    if (!updating && change.downloadDir) showToolsFoot();
  } catch (e) {
    showSettingsError(errorText(e));
  }
}

function setupSettings() {
  const quality = $<HTMLSelectElement>("set-quality");
  const format = $<HTMLSelectElement>("set-format");
  const cookies = $<HTMLSelectElement>("set-cookies");
  fillSelect(quality, QUALITIES, qualityLabel);
  fillSelect(format, VIDEO_FORMATS, formatName);
  fillSelect(cookies, BROWSERS, (b) => b.charAt(0).toUpperCase() + b.slice(1));
  quality.onchange = () => updateSettings({ defaultQuality: quality.value });
  format.onchange = () => updateSettings({ defaultFormat: format.value as VideoFormat });
  cookies.onchange = () => updateSettings({ cookiesBrowser: cookies.value });

  $("btn-folder-change").onclick = async () => {
    const picked = await open({ directory: true, defaultPath: settings.downloadDir });
    if (typeof picked === "string") await updateSettings({ downloadDir: picked });
  };
  // Back to whichever view the settings were opened from.
  settingsButton.onclick = () => showView(shownView === "settings" ? behindSettings : "settings");
  $("btn-settings-back").onclick = () => showView(behindSettings);
}

// ---------------------------------------------------------------- start-up

async function main() {
  const appWindow = getCurrentWindow();
  $("btn-min").onclick = () => appWindow.minimize();
  $("btn-close").onclick = () => appWindow.close();
  // However the window is closed: that leaves no way to undo. It does not
  // wait long for a download that is still being stopped.
  await appWindow.onCloseRequested(async () => {
    await Promise.race([forgetRemoved(), new Promise((done) => window.setTimeout(done, CLOSE_PATIENCE_MS))]);
  });
  $("btn-folder").onclick = openFolder;

  if (await api.openedFromZip().catch(() => false)) {
    // It would run, but fill the user's profile instead of its own folder.
    setStatus("Unpack the ZIP first: right-click it, choose Extract All, then open Siphon in the new folder.", true);
    urlInput.disabled = true;
    fetchButton.disabled = true;
    return;
  }

  await listen<SetupEvent>("setup", ({ payload }) => {
    if (quietSetup) return;
    const percent = payload.percent === null ? "" : ` ${Math.floor(payload.percent)}%`;
    footTools(payload.message.charAt(0).toUpperCase() + payload.message.slice(1) + percent);
  });
  await listen<AppUpdateEvent>("app-update", ({ payload }) => onAppUpdateEvent(payload));
  await listen<DownloadEvent>("download", ({ payload }) => onDownloadEvent(payload));

  settings = await api.getSettings();
  appVersion = await api.appVersion();
  setupSettings();
  showSettings();
  startToolSetup();
  setupRetryButton.onclick = startToolSetup;
  await restore();
  renderEmpty();
  setupAppUpdate();
  void setupUninstall();

  fetchButton.onclick = () => {
    if (reading) stopReading();
    else submit();
    urlInput.focus();
  };
  urlInput.oninput = () => {
    submitted = null;
    resizeInput();
  };
  urlInput.onkeydown = (e) => {
    // Enter submits; Shift+Enter adds another line.
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      submit();
    }
  };
  // Anywhere in the window: a click on a row must not make Ctrl+V stop working.
  document.addEventListener("paste", onPaste);

  downloadButton.onclick = downloadFromCard;
  coverBox.onchange = () => {
    choice.cover = coverBox.checked;
  };

  clearButton.onclick = () => toggleClearMenu();
  document.addEventListener("click", (e) => {
    if (!clearMenu.hidden && !clearGroup.contains(e.target as Node)) toggleClearMenu(false);
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") toggleClearMenu(false);
  });
  $("btn-undo").onclick = undoRemove;
  statsButton.onclick = askAboutStats;
  resumeAllButton.onclick = resumeAll;
  tryNowButton.onclick = () => {
    pacer.resumeNow(performance.now());
    pump();
  };
  // Back online: what was only waiting for that goes on at once.
  window.addEventListener("online", () => {
    for (const job of jobs) job.retryAt = 0;
    pump();
  });
  // A download that has gone quiet sends nothing that would redraw its row.
  window.setInterval(() => {
    for (const job of jobs) if (isStalled(job)) renderJob(job);
  }, 3000);

  urlInput.focus();
}

void main();
