import assert from "node:assert/strict";
import { test } from "node:test";
import type { VideoStats } from "../src/api.ts";
import { fileName, isVideoStats, STATS_FIELDS, statsRows } from "../src/stats.ts";

function stats(key: string, over: Partial<VideoStats> = {}): VideoStats {
  return {
    key,
    title: `Title of ${key}`,
    url: `https://www.youtube.com/watch?v=${key}`,
    site: "YouTube",
    channel: "Blender",
    uploaded: "2014-11-10",
    views: 23_642_161,
    likes: 110_645,
    comments: 5200,
    commentsRounded: true,
    description: "UHD High Frame rate version\nof the iconic short film",
    fetchedAt: 1_796_000_000,
    ...over,
  };
}

function job(key: string | null, path: string | null, over: Partial<VideoStats> = {}) {
  return {
    title: key ? `Row ${key}` : "Row without stats",
    url: key ? `https://www.youtube.com/watch?v=${key}` : "https://example.com/clip.mp4",
    path,
    stats: key ? stats(key, over) : null,
  };
}

test("each video gets one row, however often it was downloaded", () => {
  const rows = statsRows([
    job("Youtube:aaa", "C:\\Videos\\a 1080p.mp4"),
    job("Youtube:bbb", "C:\\Videos\\b.mp4"),
    job("Youtube:aaa", "C:\\Videos\\a.mp3"),
  ]);
  assert.equal(rows.length, 2);
  assert.deepEqual(rows.map((row) => row.key), ["Youtube:aaa", "Youtube:bbb"]);
  assert.deepEqual(rows[0].files, ["a 1080p.mp4", "a.mp3"]);
  assert.deepEqual(rows[1].files, ["b.mp4"]);
});

test("rows keep the order in which the videos first appear", () => {
  const rows = statsRows([
    job("Youtube:ccc", "c.mp4"),
    job("Youtube:aaa", "a.mp4"),
    job("Youtube:ccc", "c.mp3"),
    job("Youtube:bbb", "b.mp4"),
    job("Youtube:aaa", "a.mp3"),
  ]);
  assert.deepEqual(rows.map((row) => row.key), ["Youtube:ccc", "Youtube:aaa", "Youtube:bbb"]);
});

test("the newest numbers win, whichever download comes first in the list", () => {
  const older = { views: 100, likes: 10, fetchedAt: 1000, title: "old title" };
  const newer = { views: 250, likes: 12, fetchedAt: 2000, title: "new title" };

  const newerLast = statsRows([job("Youtube:aaa", "a.mp4", older), job("Youtube:aaa", "a.mp3", newer)]);
  assert.equal(newerLast.length, 1);
  assert.equal(newerLast[0].views, 250);
  assert.equal(newerLast[0].likes, 12);
  assert.equal(newerLast[0].fetchedAt, 2000);
  assert.equal(newerLast[0].title, "new title");
  assert.deepEqual(newerLast[0].files, ["a.mp4", "a.mp3"]);

  const newerFirst = statsRows([job("Youtube:aaa", "a.mp4", newer), job("Youtube:aaa", "a.mp3", older)]);
  assert.equal(newerFirst[0].views, 250);
  assert.equal(newerFirst[0].fetchedAt, 2000);
  assert.deepEqual(newerFirst[0].files, ["a.mp4", "a.mp3"]);
});

test("files are bare names, with either kind of slash, and never listed twice", () => {
  const rows = statsRows([
    job("Youtube:aaa", "C:\\a\\b.mp4"),
    job("Youtube:aaa", "C:/a/b.mp4"),
    job("Youtube:aaa", "D:\\other folder\\b.mp4"),
    job("Youtube:aaa", "C:\\a/mixed\\c.mkv"),
    job("Youtube:aaa", null),
  ]);
  assert.equal(rows.length, 1);
  assert.deepEqual(rows[0].files, ["b.mp4", "c.mkv"]);
  assert.equal(fileName("C:\\a\\b.mp4"), "b.mp4");
  assert.equal(fileName("/home/user/clip.webm"), "clip.webm");
  assert.equal(fileName("plain.txt"), "plain.txt");
});

test("a download without stats still gets a row", () => {
  const rows = statsRows([job("Youtube:aaa", "a.mp4"), job(null, "C:\\Videos\\clip.mp4")]);
  assert.equal(rows.length, 2);
  assert.deepEqual(rows[1], {
    key: "job:https://example.com/clip.mp4",
    title: "Row without stats",
    url: "https://example.com/clip.mp4",
    site: "",
    channel: null,
    uploaded: null,
    views: null,
    likes: null,
    comments: null,
    commentsRounded: false,
    description: null,
    fetchedAt: 0,
    files: ["clip.mp4"],
  });
});

test("two downloads of one link without stats share a row", () => {
  const rows = statsRows([job(null, "C:\\Videos\\clip.mp4"), job(null, "C:\\Videos\\clip.mp3")]);
  assert.equal(rows.length, 1);
  assert.deepEqual(rows[0].files, ["clip.mp4", "clip.mp3"]);
});

test("a row without a file path has an empty file list", () => {
  assert.deepEqual(statsRows([job("Youtube:aaa", null)])[0].files, []);
  assert.deepEqual(statsRows([]), []);
});

test("rows carry the stats fields and nothing else", () => {
  const smuggled = { ...stats("Youtube:aaa"), files: ["C:\\secret\\path.txt"], extra: true };
  const rows = statsRows([
    { title: "t", url: "u", path: "C:\\Videos\\a.mp4", stats: smuggled },
    { title: "t", url: "u", path: "C:\\Videos\\a.mp3", stats: { ...smuggled, fetchedAt: smuggled.fetchedAt + 1 } },
  ]);
  assert.deepEqual(rows, [{ ...stats("Youtube:aaa"), fetchedAt: smuggled.fetchedAt + 1, files: ["a.mp4", "a.mp3"] }]);
});

test("the jobs handed in are not changed", () => {
  const first = job("Youtube:aaa", "a.mp4", { fetchedAt: 1000 });
  const second = job("Youtube:aaa", "a.mp3", { fetchedAt: 2000, views: 7 });
  const before = JSON.stringify([first, second]);
  statsRows([first, second]);
  assert.equal(JSON.stringify([first, second]), before);
});

test("isVideoStats accepts a real object", () => {
  assert.equal(isVideoStats(stats("Youtube:aaa")), true);
  // Everything the site did not give is null, as the backend sends it.
  assert.equal(
    isVideoStats({
      key: "Instagram:Bexample",
      title: "First line of a caption",
      url: "https://www.instagram.com/reel/Bexample/",
      site: "",
      channel: null,
      uploaded: null,
      views: null,
      likes: 0,
      comments: null,
      commentsRounded: false,
      description: null,
      fetchedAt: 0,
    }),
    true,
  );
  // And what was written to a file reads back as stats.
  assert.equal(isVideoStats(JSON.parse(JSON.stringify(stats("Youtube:aaa")))), true);
});

test("isVideoStats rejects null, a string and other things that are not stats", () => {
  for (const value of [null, undefined, "stats", 5, true, [], {}, () => stats("x")]) {
    assert.equal(isVideoStats(value), false);
  }
});

test("isVideoStats rejects an object with a missing key", () => {
  for (const key of Object.keys(stats("Youtube:aaa"))) {
    const partial: Record<string, unknown> = { ...stats("Youtube:aaa") };
    delete partial[key];
    assert.equal(isVideoStats(partial), false, `accepted stats without "${key}"`);
  }
});

test("isVideoStats rejects a number where a string belongs, and the other way round", () => {
  const good = stats("Youtube:aaa");
  assert.equal(isVideoStats({ ...good, title: 5 }), false);
  assert.equal(isVideoStats({ ...good, key: 5 }), false);
  assert.equal(isVideoStats({ ...good, url: null }), false);
  assert.equal(isVideoStats({ ...good, site: null }), false);
  assert.equal(isVideoStats({ ...good, channel: 5 }), false);
  assert.equal(isVideoStats({ ...good, uploaded: 20141110 }), false);
  assert.equal(isVideoStats({ ...good, description: ["a"] }), false);
  assert.equal(isVideoStats({ ...good, views: "23642161" }), false);
  assert.equal(isVideoStats({ ...good, likes: Number.NaN }), false);
  assert.equal(isVideoStats({ ...good, comments: Infinity }), false);
  assert.equal(isVideoStats({ ...good, commentsRounded: "yes" }), false);
  assert.equal(isVideoStats({ ...good, fetchedAt: "now" }), false);
  assert.equal(isVideoStats({ ...good, fetchedAt: null }), false);
});

test("isVideoStats rejects numbers the backend would not take as a count", () => {
  const good = stats("Youtube:aaa");
  assert.equal(isVideoStats({ ...good, views: -1 }), false);
  assert.equal(isVideoStats({ ...good, likes: 1.5 }), false);
  assert.equal(isVideoStats({ ...good, comments: 2 ** 60 }), false);
  assert.equal(isVideoStats({ ...good, fetchedAt: -1 }), false);
  assert.equal(isVideoStats({ ...good, fetchedAt: 1796000000.5 }), false);
  // Zero is a real count, and a view count may well be past 32 bits.
  assert.equal(isVideoStats({ ...good, views: 0, likes: 0, comments: 0, fetchedAt: 0 }), true);
  assert.equal(isVideoStats({ ...good, views: 6_152_705_783 }), true);
});

test("a stats file can hold eleven things, each with a tick box of its own", () => {
  // The backend goes by these names (`Field` in src-tauri/src/stats.rs).
  assert.deepEqual(
    STATS_FIELDS.map((choice) => choice.field),
    ["title", "views", "likes", "comments", "description", "link", "uploaded", "channel", "site", "files", "asOf"],
  );
  // The words next to the boxes, each beside the field it stands for. The README lists them too.
  assert.deepEqual(
    STATS_FIELDS.map((choice) => `${choice.field}: ${choice.label}`),
    [
      "title: title",
      "views: views",
      "likes: likes",
      "comments: comments",
      "description: description",
      "link: link",
      "uploaded: upload date",
      "channel: channel",
      "site: site",
      "files: file names",
      "asOf: time read",
    ],
  );
  for (const choice of STATS_FIELDS) {
    // Longer words would not fit a column of tick boxes in the narrowest window.
    assert.ok(choice.label.length > 0 && choice.label.length <= 11, choice.label);
    assert.ok(choice.hint.length > 0, choice.field);
    assert.equal(choice.hint.includes("\n"), false, choice.field);
  }
});
