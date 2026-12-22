import assert from "node:assert/strict";
import { test } from "node:test";
import { isNoNetwork, RETRY_DELAYS_MS, retryDelay } from "../src/retry.ts";

test("a dropped or slow connection is tried again, later each time, and not for ever", () => {
  for (const error of [
    "[youtube] abc123: Unable to download webpage: The read operation timed out",
    "That site did not answer in time",
    "Unable to download video data: HTTP Error 403: Forbidden",
    "HTTP Error 503: Service Unavailable",
    "[WinError 10054] An existing connection was forcibly closed by the remote host",
    "<urlopen error [Errno 11001] getaddrinfo failed>",
    "This download is already running",
    "The download stopped unexpectedly",
  ]) {
    assert.deepEqual([0, 1, 2].map((tries) => retryDelay(error, tries)), [...RETRY_DELAYS_MS, null], error);
  }
  assert.ok(RETRY_DELAYS_MS[1] > RETRY_DELAYS_MS[0]);
});

test("what another try cannot change fails at once", () => {
  for (const error of [
    "[youtube] abc123: Private video",
    "[generic] Unsupported URL: https://example.com/",
    "HTTP Error 404: Not Found",
    "Not enough disk space: about 3.0 GB needed, 1.0 GB free",
    "",
  ]) {
    assert.equal(retryDelay(error, 0), null, error);
  }
});

test("a missing connection is told from a site that fails", () => {
  assert.equal(isNoNetwork("Failed to resolve 'www.youtube.com' ([Errno 11001] getaddrinfo failed)"), true);
  assert.equal(isNoNetwork("HTTP Error 503: Service Unavailable"), false);
});
