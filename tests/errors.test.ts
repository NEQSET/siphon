import assert from "node:assert/strict";
import { test } from "node:test";
import { isYouTubeAddress, plainError } from "../src/errors.ts";

const YOUTUBE = { youtube: true, cookiesBrowser: "off" };
const OTHER = { youtube: false, cookiesBrowser: "off" };

const REFUSED = /^YouTube is refusing this connection for now/;

test("the bot check is said in plain words, as yt-dlp really words it", () => {
  // Copied from a real refusal: a typographic apostrophe, options and two links.
  const raw =
    "[youtube] sSZt_TTKt38: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication. " +
    "See https://github.com/yt-dlp/yt-dlp/wiki/FAQ#how-do-i-pass-cookies-to-yt-dlp for how to manually pass cookies. " +
    "Also see https://github.com/yt-dlp/yt-dlp/wiki/Extractors#exporting-youtube-cookies for tips on effectively exporting YouTube cookies";
  const plain = plainError(raw, YOUTUBE);
  assert.match(plain, REFUSED);
  assert.match(plain, /Wait a while and try again, or try from another network\.$/);
  assert.doesNotMatch(plain, /--cookies|github\.com|\[youtube\]/);
});

test("YouTube's other ways of turning a connection away read the same", () => {
  for (const raw of [
    "[youtube] aqz-KE-bpKQ: This content isn't available, try again later.",
    "[youtube] aqz-KE-bpKQ: Sign in to confirm you're not a bot.",
    "[youtube] aqz-KE-bpKQ: Video unavailable. The current session has been rate-limited by YouTube for up to an hour.",
    "Unable to download webpage: HTTP Error 429: Too Many Requests",
  ]) {
    assert.match(plainError(raw, YOUTUBE), REFUSED, raw);
  }
});

test("a refusal is recognised by yt-dlp's own label when the caller cannot tell the site", () => {
  assert.match(plainError("[youtube] abc: Sign in to confirm you’re not a bot.", OTHER), REFUSED);
  assert.match(plainError("[youtube:tab] @Name: Sign in to confirm you’re not a bot.", OTHER), REFUSED);
});

test("another site's 429 is not blamed on YouTube", () => {
  const raw = "[Instagram] DePl7k1Trg3: Unable to download webpage: HTTP Error 429: Too Many Requests";
  assert.equal(plainError(raw, OTHER), raw);
});

test("locked browser cookies say which browser and what to change", () => {
  // Copied from a real failure with Browser cookies set to a Chromium browser.
  const raw = "Failed to decrypt with DPAPI. See https://github.com/yt-dlp/yt-dlp/issues/10927 for more info";
  const plain = plainError(raw, { youtube: false, cookiesBrowser: "chrome" });
  assert.match(plain, /^Siphon could not read the cookies of Chrome\./);
  assert.match(plain, /set Browser cookies to Firefox or to off, then try again\.$/);
  assert.doesNotMatch(plain, /DPAPI|github\.com/);
  // The same family: the browser is open and holds its cookie file.
  const copy = "Could not copy Chrome cookie database. See https://github.com/yt-dlp/yt-dlp/issues/7271 for more info";
  assert.match(plainError(copy, { youtube: true, cookiesBrowser: "edge" }), /^Siphon could not read the cookies of Edge\./);
});

test("a cookies problem wins over a refusal: it is the thing to fix first", () => {
  const both = "[youtube] abc: Sign in to confirm you’re not a bot. Failed to decrypt with DPAPI.";
  assert.match(plainError(both, { youtube: true, cookiesBrowser: "brave" }), /cookies of Brave/);
});

test("a browser with no cookies to read is named too", () => {
  const raw = 'could not find firefox cookies database in "C:\\Users\\someone\\AppData\\Roaming\\Mozilla\\Firefox\\Profiles"';
  const plain = plainError(raw, { youtube: false, cookiesBrowser: "firefox" });
  assert.match(plain, /^Siphon found no cookies for Firefox\./);
  assert.match(plain, /set Browser cookies to another browser or to off/);
  assert.doesNotMatch(plain, /someone|AppData/);
});

test("with the setting unknown the message still reads as a sentence", () => {
  const raw = "Failed to decrypt with DPAPI.";
  assert.match(plainError(raw, { youtube: false, cookiesBrowser: "off" }), /cookies of the browser\./);
  assert.match(plainError(raw, { youtube: false, cookiesBrowser: "" }), /cookies of the browser\./);
});

test("everything else is shown as it came", () => {
  for (const raw of [
    "",
    "[youtube] aqz-KE-bpKQ: Video unavailable. This video is private",
    "This video is age-restricted. Turn on Browser cookies in settings, with a browser where you are signed in to YouTube, then try again.",
    "Not available as MP4 without re-encoding. Available as MKV or WebM.",
    "That doesn't look like a link",
  ]) {
    assert.equal(plainError(raw, YOUTUBE), raw);
    assert.equal(plainError(raw, OTHER), raw);
  }
});

test("a YouTube link is known by its address", () => {
  for (const url of [
    "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
    "https://youtu.be/aqz-KE-bpKQ",
    "https://m.youtube.com/shorts/ljj8nhLYt6A",
    "https://music.youtube.com/playlist?list=OLAK5uy_abcdefghij",
    "https://www.youtube-nocookie.com/embed/aqz-KE-bpKQ",
    "  https://www.youtube.com/@Name  ",
  ]) {
    assert.equal(isYouTubeAddress(url), true, url);
  }
  for (const url of [
    "https://www.instagram.com/reel/Cexample123/",
    "https://notyoutube.com/watch?v=aqz-KE-bpKQ",
    "https://youtube.com.example.org/watch?v=aqz-KE-bpKQ",
    "not a link",
    "",
  ]) {
    assert.equal(isYouTubeAddress(url), false, url);
  }
});
