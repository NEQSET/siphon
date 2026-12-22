// Which failures are worth another try by itself, and after what pause.

/** The pause before each automatic try. A site that just dropped the connection is not asked again at once. */
export const RETRY_DELAYS_MS = [10_000, 60_000];

const NO_NETWORK =
  /getaddrinfo failed|Failed to resolve|Network is unreachable|No address associated|name resolution/i;

/** Failures that usually go away on a second attempt. */
const TEMPORARY = new RegExp(
  [
    NO_NETWORK.source,
    "HTTP Error (403|429|5\\d\\d)",
    "timed out|timeout|connection|temporar",
    // Siphon's own words: a lookup that was given up on, and a download
    // whose earlier run has not quite let go of its files.
    "did not answer in time|already running",
    // How a yt-dlp ends whose own file was replaced by an update as it started.
    "stopped unexpectedly",
    // The video is complete, only held on to by another program.
    "could not move the file",
  ].join("|"),
  "i",
);

/** The PC itself seems to be without a connection. */
export function isNoNetwork(error: string): boolean {
  return NO_NETWORK.test(error);
}

/** How long to wait before trying again, or null when the error is final or the tries are used up. */
export function retryDelay(error: string, triesUsed: number): number | null {
  if (!TEMPORARY.test(error)) return null;
  return RETRY_DELAYS_MS[triesUsed] ?? null;
}
