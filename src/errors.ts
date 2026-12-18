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

/**
 * The error as it should be shown. Errors Siphon has no better words for
 * come back unchanged.
 */
export function plainError(message: string, context: ErrorContext): string {
  if (COOKIES_LOCKED.some((sign) => sign.test(message))) {
    return (
      `Siphon could not read the cookies of ${browserName(context.cookiesBrowser)}. ` +
      "Chrome, Edge and similar browsers lock their cookies on Windows. " +
      "In settings, set Browser cookies to Firefox or to off, then try again."
    );
  }
  if (COOKIES_MISSING.test(message)) {
    return (
      `Siphon found no cookies for ${browserName(context.cookiesBrowser)}. Is it installed, and have you used it? ` +
      "In settings, set Browser cookies to another browser or to off, then try again."
    );
  }
  // yt-dlp begins its lines with the site's name in brackets.
  const aboutYouTube = context.youtube || /^\s*\[youtube/i.test(message);
  if (aboutYouTube && isYouTubeRefusal(message)) {
    return (
      "YouTube is refusing this connection for now: it wants proof that you are not a bot. " +
      "Wait a while and try again, or try from another network."
    );
  }
  return message;
}
