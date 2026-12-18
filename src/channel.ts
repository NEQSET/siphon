// The channel view: one YouTube channel's videos, Shorts and live streams,
// each with a tick box, so the wanted ones can be sent to the download list.
// It knows nothing about downloads itself; everything outside the view goes
// through the host that main.ts hands in.

import type { ChannelPage, ChannelTab, ChannelVideo } from "./api";
import { formatCount, formatDuration } from "./format";

export interface ChannelPickerHost {
  /** "1080p MP4": what ticked videos will be downloaded as. */
  targetLabel(): string;
  /** Ask the backend for one page (waits for the tools first). */
  list(url: string, tab: ChannelTab, start: number): Promise<ChannelPage>;
  /** Is this video already in the download list with the same quality and format? */
  inList(videoId: string): boolean;
  /** Queue the chosen videos and report in the status line. */
  add(items: { url: string; title: string }[]): void;
  /** Leave the picker. */
  close(): void;
}

/** The tabs in the order YouTube shows them. */
const TABS: ChannelTab[] = ["videos", "shorts", "live"];

/** What each tab holds, for "This channel has no …". */
const CONTENTS: Record<ChannelTab, string> = { videos: "videos", shorts: "shorts", live: "live streams" };

interface Row {
  video: ChannelVideo;
  root: HTMLLabelElement;
  box: HTMLInputElement;
  /** The grey line under the title. */
  sub: HTMLElement;
  /** Already in the download list, as of the last time the view was shown. */
  inList: boolean;
}

/** What is known about one tab of the channel that is open, and the list that shows it. */
interface TabState {
  /** The rows in YouTube's order, by video id. */
  rows: Map<string, Row>;
  ticked: Set<string>;
  /** Position of the next page; null when the end was reached. */
  nextStart: number | null;
  loading: boolean;
  /** The first page has arrived. */
  loaded: boolean;
  /** The channel has no such tab. */
  missing: boolean;
  /** Why the first page could not be read. */
  error: string | null;
  /** A later page could not be read; the rows already there stay. */
  moreError: boolean;
  /** The scrolling list: the rows, then `end`. */
  list: HTMLElement;
  /** What follows the rows: a note, a button, both or nothing. */
  end: HTMLElement;
  note: HTMLElement;
  /** "load 50 more", or "try again" after a failure. */
  more: HTMLButtonElement;
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

function messageOf(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
}

/** The handle or id at the end of a channel link, shown until YouTube gives the real name. */
function handleIn(url: string): string {
  const last = url.split("/").filter(Boolean).pop() ?? "";
  try {
    return decodeURIComponent(last);
  } catch {
    return last;
  }
}

export function createChannelPicker(host: ChannelPickerHost): {
  /** Read the channel's first page. Resolves once there is something to show; rejects with a plain message otherwise. */
  load(url: string, tab: ChannelTab): Promise<void>;
  /** Called whenever the view is shown (the default quality or the download list may have changed). */
  refresh(): void;
} {
  const nameLine = $("channel-name");
  const targetLine = $("channel-target");
  const addButton = $<HTMLButtonElement>("btn-channel-add");

  /** Increases with every load(), so an answer meant for an earlier channel can be ignored. */
  let session = 0;
  let channelUrl = "";
  let current: ChannelTab = "videos";
  /** How many videos a full page holds, as the backend last said. */
  let pageSize = 50;
  const chips: Record<ChannelTab, HTMLButtonElement> = {
    videos: buildChip("videos"),
    shorts: buildChip("shorts"),
    live: buildChip("live"),
  };
  const state: Record<ChannelTab, TabState> = { videos: newTab("videos"), shorts: newTab("shorts"), live: newTab("live") };
  for (const tab of TABS) $("channel-foot").before(state[tab].list);
  renderCounts();

  $("btn-select-all").onclick = () => {
    const { rows, ticked } = state[current];
    for (const row of rows.values()) {
      // Left for a tick by hand: not downloadable yet, members only, or already in the list.
      if (row.video.blocked !== null || row.video.membersOnly || row.inList) continue;
      row.box.checked = true;
      ticked.add(row.video.id);
    }
    renderCounts();
  };

  // Only the tab that is showing: ticks made with care on another tab are not thrown away.
  $("btn-select-none").onclick = () => {
    const { rows, ticked } = state[current];
    for (const id of ticked) {
      const row = rows.get(id);
      if (row) row.box.checked = false;
    }
    ticked.clear();
    renderCounts();
  };

  addButton.onclick = () => {
    // In the order of the tabs and of the lists, not in the order the ticks were made.
    const items: { url: string; title: string }[] = [];
    for (const tab of TABS) {
      for (const row of state[tab].rows.values()) {
        if (state[tab].ticked.has(row.video.id)) items.push({ url: row.video.url, title: row.video.title });
      }
    }
    if (items.length > 0) host.add(items);
  };

  $("btn-channel-back").onclick = () => host.close();

  function buildChip(tab: ChannelTab): HTMLButtonElement {
    const chip = document.createElement("button");
    chip.onclick = () => showTab(tab);
    $("channel-tabs").append(chip);
    return chip;
  }

  /**
   * An empty tab with a list element of its own, shown or hidden as a
   * whole, so its rows, its place in the list and its loaded pictures
   * survive a look at another tab. Every channel gets new ones: the browser
   * remembers how far a hidden list was scrolled, and an emptied list that
   * is filled again would show the next channel from that place.
   */
  function newTab(tab: ChannelTab): TabState {
    const list = document.createElement("div");
    list.className = "pick-list";
    list.hidden = tab !== current;
    const end = document.createElement("div");
    end.className = "pick-end";
    end.hidden = true;
    const note = document.createElement("div");
    note.className = "pick-note";
    const more = document.createElement("button");
    more.className = "text-btn";
    more.onclick = () => void loadPage(tab);
    end.append(note, more);
    list.append(end);
    return {
      rows: new Map(),
      ticked: new Set(),
      nextStart: null,
      loading: false,
      loaded: false,
      missing: false,
      error: null,
      moreError: false,
      list,
      end,
      note,
      more,
    };
  }

  /** The tick counts on the tabs and on the add button. */
  function renderCounts() {
    let total = 0;
    for (const tab of TABS) {
      const count = state[tab].ticked.size;
      total += count;
      chips[tab].textContent = count > 0 ? `${tab} ${count}` : tab;
      chips[tab].classList.toggle("selected", tab === current);
    }
    addButton.disabled = total === 0;
    addButton.textContent = total === 0 ? "add videos" : `add ${total} ${total === 1 ? "video" : "videos"}`;
  }

  /** What follows a tab's rows: a note, a button, both or nothing. */
  function renderTab(tab: ChannelTab) {
    const { end, note, more, loaded, loading, missing, error, moreError, nextStart, rows } = state[tab];
    let message = "";
    let button = "";
    if (missing || (loaded && rows.size === 0 && nextStart === null)) {
      message = `This channel has no ${CONTENTS[tab]}.`;
    } else if (!loaded) {
      if (loading) {
        message = "reading channel…";
      } else if (error !== null) {
        message = error;
        button = "try again";
      }
    } else if (nextStart !== null) {
      button = loading ? "loading…" : moreError ? "couldn't load more · try again" : `load ${pageSize} more`;
    }
    note.textContent = message;
    note.hidden = message === "";
    note.classList.toggle("error", !loaded && error !== null);
    more.textContent = button;
    more.hidden = button === "";
    more.disabled = loading;
    end.hidden = message === "" && button === "";
  }

  function showTab(tab: ChannelTab) {
    current = tab;
    for (const other of TABS) state[other].list.hidden = other !== tab;
    renderCounts();
    // A tab is read the first time it is looked at. After a failure the
    // "try again" button decides, not a second look.
    const { loaded, loading, missing, error } = state[tab];
    if (!loaded && !loading && !missing && error === null) void loadPage(tab);
  }

  /** Read the tab's next page (its first, if it has none yet) and put the answer where it belongs. */
  async function loadPage(tab: ChannelTab): Promise<void> {
    const mine = session;
    const tabState = state[tab];
    const start = tabState.loaded ? tabState.nextStart : 1;
    if (tabState.loading || tabState.missing || start === null) return;
    tabState.loading = true;
    tabState.error = null;
    tabState.moreError = false;
    renderTab(tab);
    try {
      const page = await host.list(channelUrl, tab, start);
      // The answer belongs to the tab it was asked for, whatever tab is
      // showing by now. Only another channel opened in the meantime makes
      // it worthless.
      if (mine !== session) return;
      applyPage(tab, page);
    } catch (e) {
      if (mine !== session) return;
      // Rows that are already there stay; only the button changes.
      if (tabState.loaded) tabState.moreError = true;
      else tabState.error = messageOf(e);
    }
    tabState.loading = false;
    renderTab(tab);
  }

  function applyPage(tab: ChannelTab, page: ChannelPage) {
    const tabState = state[tab];
    if (page.channel) {
      nameLine.textContent = page.channel;
      nameLine.title = page.channel;
    }
    if (page.tabMissing && !tabState.loaded) {
      tabState.missing = true;
      return;
    }
    tabState.loaded = true;
    tabState.nextStart = page.nextStart;
    pageSize = page.pageSize;
    for (const video of page.entries) {
      // A new upload pushes everything down one place, so a later page can
      // begin with a video that is already listed.
      if (!tabState.rows.has(video.id)) addRow(tab, video);
    }
  }

  /** Rows are built once and only touched up afterwards, so ticking never redraws the list. */
  function addRow(tab: ChannelTab, video: ChannelVideo) {
    const { rows, ticked, end } = state[tab];
    const root = document.createElement("label");
    const box = document.createElement("input");
    box.type = "checkbox";
    box.disabled = video.blocked !== null;
    box.onchange = () => {
      if (box.checked) ticked.add(video.id);
      else ticked.delete(video.id);
      renderCounts();
    };

    const thumb = document.createElement("span");
    thumb.className = tab === "shorts" ? "thumb short" : "thumb";
    const image = document.createElement("img");
    image.loading = "lazy";
    image.decoding = "async";
    image.referrerPolicy = "no-referrer";
    image.alt = "";
    // A picture that fails to load is hidden, which leaves the dark box
    // instead of a broken-image mark.
    image.onerror = () => {
      image.hidden = true;
    };
    image.src = video.thumbnail;
    thumb.append(image);

    const text = document.createElement("span");
    text.className = "pick-text";
    const title = document.createElement("span");
    title.className = "pick-title";
    title.textContent = video.title;
    title.title = video.title;
    const sub = document.createElement("span");
    sub.className = "pick-sub";
    text.append(title, sub);

    root.append(box, thumb, text);
    const row: Row = { video, root, box, sub, inList: false };
    markRow(row);
    rows.set(video.id, row);
    end.before(root);
  }

  /** The row's grey line and its dimming, which both depend on what is in the download list. */
  function markRow(row: Row) {
    const { video } = row;
    row.inList = host.inList(video.id);
    const blocked = video.blocked !== null;
    const dim = blocked || video.membersOnly || row.inList;
    row.root.className = `pick${dim ? " dim" : ""}${blocked ? " blocked" : ""}`;
    row.sub.textContent = [
      video.blocked,
      video.membersOnly ? "members only" : null,
      row.inList ? "in list" : null,
      video.duration ? formatDuration(video.duration) : null,
      video.views === null ? null : `${formatCount(video.views)} ${video.views === 1 ? "view" : "views"}`,
      video.age,
    ]
      .filter(Boolean)
      .join(" · ");
  }

  /** Forget the channel that was open and start empty for another one. */
  function reset(url: string) {
    channelUrl = url;
    const handle = handleIn(url);
    nameLine.textContent = handle;
    nameLine.title = handle;
    for (const tab of TABS) {
      const fresh = newTab(tab);
      state[tab].list.replaceWith(fresh.list);
      state[tab] = fresh;
    }
    renderCounts();
  }

  async function load(url: string, tab: ChannelTab): Promise<void> {
    const mine = ++session;
    reset(url);
    // The tab the link pointed at comes first. If the channel has no such
    // tab, the others are tried in their usual order.
    for (const candidate of [tab, ...TABS.filter((other) => other !== tab)]) {
      await loadPage(candidate);
      // Overtaken by a newer load: this one ends quietly, its caller has moved on.
      if (mine !== session) return;
      const { error, missing } = state[candidate];
      if (error !== null) throw new Error(error);
      if (!missing) {
        showTab(candidate);
        return;
      }
    }
    throw new Error("That channel has no videos, shorts or live streams.");
  }

  function refresh() {
    targetLine.textContent = `as ${host.targetLabel()}`;
    for (const tab of TABS) {
      for (const row of state[tab].rows.values()) markRow(row);
    }
  }

  return { load, refresh };
}
