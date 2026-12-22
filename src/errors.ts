// Saying yt-dlp's errors in words the person at the window can act on.
//
// The raw wording is still what the rest of the window works with: the
// slowing of YouTube batches (pace.ts) recognises a refusal by it. Only the
// text that ends up on screen goes through here.

// With its ending, so that Node can run this file directly in the tests.
import { isYouTubeRefusal } from "./pace.ts";

/** What the caller knows about the failed lookup or download. */
export interface ErrorContext {
  /** The link is a YouTube one. */
  youtube: boolean;
  /** The "Browser cookies" setting: "off" or a browser's name. */
  cookiesBrowser: string;
}

/** Chrome, Edge and the like keep their cookies locked against other programs on Windows. */
const COOKIES_LOCKED = [/Failed to decrypt with DPAPI/i, /Could not copy \w+ cookie database/i];
/** The chosen browser is not installed, or has never been used. */
const COOKIES_MISSING = /could not find \w+ cookies database/i;

/** "chrome" -> "Chrome"; with cookies off, which should not happen here, "the browser". */
function browserName(setting: string): string {
  const name = setting.trim();
  if (name === "" || name === "off") return "the browser";
  return name.charAt(0).toUpperCase() + name.slice(1);
}

/** A link on YouTube, by its address alone. */
export function isYouTubeAddress(url: string): boolean {
  try {
    const host = new URL(url.trim()).hostname.toLowerCase();
    return /(^|\.)(youtube\.com|youtu\.be|youtube-nocookie\.com)$/.test(host);
  } catch {
    return false;
  }
}

/** What the more common errors mean, tried in this order. "{site}" is YouTube or "The site". */
const MEANINGS: [RegExp, string][] = [
  [
    /getaddrinfo failed|Failed to resolve|Network is unreachable|No address associated|name resolution/i,
    "No connection. Check your internet, and the link.",
  ],
  [/private video|video is private|account is private/i, "This video is private."],
  [
    /in your country|geo.?restrict|from your location/i,
    "Not available in your country.",
  ],
  [
    /confirm your age|age.restricted\b.*cookies/i,
    "Age-restricted. In settings, set Browser cookies to a browser where you are signed in to YouTube.",
  ],
  [
    /login required|need to log in|only available for registered users|--cookies/i,
    "Only for signed-in users. In settings, set Browser cookies to a browser where you are signed in.",
  ],
  [/has been removed|no longer available|has been terminated|Video unavailable\W*$/i, "This video is no longer available."],
  [/Unsupported URL/i, "Siphon can't download from that page."],
  [/no video in this|No video could be found|No video formats found/i, "No video at that link."],
  [/HTTP Error 404/i, "Nothing at that link. Check it for typing errors."],
  [/HTTP Error 403/i, "{site} refused the download. Try again later."],
  [/HTTP Error (429|5\d\d)/i, "{site} is busy. Try again later."],
  [/timed out|timeout|did not answer in time/i, "{site} did not answer. Try again."],
];

/** "[youtube] aqz-KE-bpKQ: " in front of yt-dlp's own words. */
const LABEL = /^\s*\[[\w:.+-]+\]\s+(?:[\w-]+:\s+)?/;

/**
 * The error as it should be shown. Errors Siphon has no better words for
 * keep their own, without yt-dlp's label in front.
 */
export function plainError(message: string, context: ErrorContext): string {
  if (COOKIES_LOCKED.some((sign) => sign.test(message))) {
    return (
      `Siphon could not read the cookies of ${browserName(context.cookiesBrowser)}. ` +
      "In settings, set Browser cookies to Firefox or Off."
    );
  }
  if (COOKIES_MISSING.test(message)) {
    return (
      `Siphon found no cookies for ${browserName(context.cookiesBrowser)}. ` +
      "In settings, set Browser cookies to another browser or Off."
    );
  }
  // yt-dlp begins its lines with the site's name in brackets.
  const aboutYouTube = context.youtube || /^\s*\[youtube/i.test(message);
  if (aboutYouTube && isYouTubeRefusal(message)) {
    return "YouTube is refusing this connection for now. Wait a while, or try another network.";
  }
  const meaning = MEANINGS.find(([sign]) => sign.test(message));
  if (meaning) return meaning[1].replace("{site}", aboutYouTube ? "YouTube" : "The site");
  return message.replace(LABEL, "") || message;
}
