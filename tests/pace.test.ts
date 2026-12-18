import assert from "node:assert/strict";
import { test } from "node:test";
import { createPacer, DEFAULT_PACE, isYouTubeRefusal, planStarts } from "../src/pace.ts";
import type { Pacer } from "../src/pace.ts";

const SMALL = { capacity: 3, refillMs: 1000, pauseMs: 60_000 };

/** Take slots at one moment until none is left; returns how many there were. */
function drain(pacer: Pacer, now: number): number {
  let taken = 0;
  while (pacer.take(now)) taken++;
  return taken;
}

test("the normal pace is twenty at once, then two a minute", () => {
  assert.deepEqual(DEFAULT_PACE, { capacity: 20, refillMs: 30_000, pauseMs: 900_000 });
});

test("a full bucket gives exactly `capacity` takes, then no more", () => {
  const pacer = createPacer(DEFAULT_PACE, 0);
  assert.equal(pacer.available(0), 20);
  assert.equal(drain(pacer, 0), 20);
  assert.equal(pacer.take(0), false);
  assert.equal(pacer.available(0), 0);
});

test("one slot comes back after refillMs", () => {
  const pacer = createPacer(SMALL, 5000);
  drain(pacer, 5000);
  assert.equal(pacer.available(5999), 0);
  assert.equal(pacer.available(6000), 1);
  assert.equal(pacer.take(6000), true);
  assert.equal(pacer.take(6000), false);
});

test("three slots are back after 3 × refillMs + 1", () => {
  const pacer = createPacer(DEFAULT_PACE, 0);
  drain(pacer, 0);
  assert.equal(pacer.available(3 * 30_000 + 1), 3);
});

test("the bucket never holds more than `capacity`, however long it idles", () => {
  const pacer = createPacer(SMALL, 0);
  drain(pacer, 0);
  assert.equal(pacer.available(10_000_000), 3);
  assert.equal(drain(pacer, 10_000_000), 3);
  // Idling while full earns nothing extra either.
  const idle = createPacer(SMALL, 0);
  assert.equal(drain(idle, 99_999_999), 3);
});

test("slots are earned by elapsed time, not by how often anyone asks", () => {
  const often = createPacer(SMALL, 0);
  drain(often, 0);
  for (let t = 0; t <= 2500; t += 7) often.available(t);
  const rarely = createPacer(SMALL, 0);
  drain(rarely, 0);
  assert.equal(often.available(2500), 2);
  assert.equal(rarely.available(2500), 2);
});

test("the wait for a slot starts when the bucket stops being full", () => {
  const pacer = createPacer(SMALL, 0);
  // Full and idle until 50 s; the first take there starts the wait.
  assert.equal(pacer.take(50_000), true);
  assert.equal(pacer.available(50_999), 2);
  assert.equal(pacer.available(51_000), 3);
});

test("time going backwards changes nothing", () => {
  const pacer = createPacer(SMALL, 10_000);
  drain(pacer, 10_000);
  assert.equal(pacer.available(4000), 0);
  assert.equal(pacer.take(0), false);
  assert.equal(pacer.msUntilNext(4000), 1000);
  // The slot still comes back when it was due, neither sooner nor later.
  assert.equal(pacer.available(10_999), 0);
  assert.equal(pacer.available(11_000), 1);
});

test("after msUntilNext a take succeeds", () => {
  const pacer = createPacer(SMALL, 0);
  assert.equal(pacer.msUntilNext(0), 0);
  drain(pacer, 250);
  const wait = pacer.msUntilNext(400);
  assert.equal(wait, 850);
  assert.equal(pacer.take(400 + wait - 1), false);
  assert.equal(pacer.take(400 + wait), true);
});

test("after msUntilNext a take succeeds with times that are not whole numbers", () => {
  const pacer = createPacer({ capacity: 1, refillMs: 30_000, pauseMs: 1 }, 0.1);
  assert.equal(pacer.take(1000.1), true);
  const now = 7777.7000000001;
  assert.equal(pacer.take(now + pacer.msUntilNext(now)), true);
});

test("the first refusal holds everything for pauseMs", () => {
  const pacer = createPacer(SMALL, 0);
  assert.equal(pacer.hold(0), null);
  pacer.refused(1000);
  assert.deepEqual(pacer.hold(1000), { until: 61_000 });
  assert.equal(pacer.available(1000), 0);
  assert.equal(pacer.take(1000), false);
  assert.equal(pacer.msUntilNext(1000), 60_000);
  assert.equal(pacer.take(60_999), false);
  assert.equal(pacer.msUntilNext(60_999), 1);
});

test("after the hold ends, takes work again", () => {
  const pacer = createPacer(SMALL, 0);
  pacer.refused(1000);
  assert.equal(pacer.hold(61_000), null);
  assert.equal(pacer.available(61_000), 3);
  assert.equal(pacer.take(61_000), true);
});

test("a hold does not refill the bucket specially", () => {
  const pacer = createPacer({ capacity: 3, refillMs: 1000, pauseMs: 1500 }, 0);
  drain(pacer, 0);
  pacer.refused(0);
  // 1.5 s of pause is worth one slot, exactly as it would be without the pause.
  assert.equal(pacer.msUntilNext(0), 1500);
  assert.equal(pacer.available(1500), 1);
  assert.equal(drain(pacer, 1500), 1);
});

test("a second refusal with no success in between stops until resumeNow", () => {
  const pacer = createPacer(SMALL, 0);
  pacer.refused(1000);
  assert.equal(pacer.take(61_000), true);
  pacer.refused(62_000);
  assert.deepEqual(pacer.hold(62_000), { stopped: true });
  assert.equal(pacer.msUntilNext(62_000), Infinity);
  assert.equal(pacer.available(62_000), 0);
  // No amount of waiting ends a stop.
  assert.equal(pacer.take(99_999_999), false);
  assert.deepEqual(pacer.hold(99_999_999), { stopped: true });

  pacer.resumeNow(100_000_000);
  assert.equal(pacer.hold(100_000_000), null);
  assert.equal(pacer.take(100_000_000), true);
});

test("refusals that arrive during the hold belong to it", () => {
  const pacer = createPacer(SMALL, 0);
  pacer.refused(1000);
  pacer.refused(1500);
  pacer.refused(30_000);
  assert.deepEqual(pacer.hold(30_000), { until: 61_000 });
  assert.equal(pacer.hold(61_000), null);
});

test("succeeded() resets the streak", () => {
  const pacer = createPacer(SMALL, 0);
  pacer.refused(1000);
  assert.equal(pacer.take(61_000), true);
  pacer.succeeded();
  // With a success in between, the next refusal is a first one again: a timed hold, not a stop.
  pacer.refused(70_000);
  assert.deepEqual(pacer.hold(70_000), { until: 130_000 });
  assert.equal(pacer.hold(130_000), null);
});

test("resumeNow ends a timed hold and clears the streak", () => {
  const pacer = createPacer(SMALL, 0);
  pacer.refused(1000);
  pacer.resumeNow(2000);
  assert.equal(pacer.hold(2000), null);
  assert.equal(pacer.take(2000), true);
  pacer.refused(3000);
  assert.deepEqual(pacer.hold(3000), { until: 63_000 });
});

const yt = (id: string) => ({ id, youtube: true });
const other = (id: string) => ({ id, youtube: false });

test("planStarts respects the active limit and keeps the order", () => {
  const pacer = createPacer(DEFAULT_PACE, 0);
  const queued = [yt("a"), other("b"), yt("c"), yt("d"), other("e")];
  assert.deepEqual(planStarts(queued, 0, 3, pacer, 0), { start: ["a", "b", "c"], held: 0 });
  assert.equal(pacer.available(0), 18);
  assert.deepEqual(planStarts(queued.slice(3), 2, 3, pacer, 0), { start: ["d"], held: 0 });
});

test("planStarts starts nothing when the limit is already reached", () => {
  const pacer = createPacer(DEFAULT_PACE, 0);
  assert.deepEqual(planStarts([yt("a"), other("b")], 3, 3, pacer, 0), { start: [], held: 0 });
  assert.deepEqual(planStarts([yt("a"), other("b")], 5, 3, pacer, 0), { start: [], held: 0 });
  assert.equal(pacer.available(0), 20);
});

test("planStarts lets other sites pass held YouTube jobs and counts the held ones", () => {
  const pacer = createPacer(SMALL, 0);
  drain(pacer, 0);
  const queued = [yt("a"), yt("b"), other("c"), yt("d"), other("e"), other("f"), other("g"), yt("h")];
  // Three places are free; the limit is reached at "f", so "h" is never looked at.
  assert.deepEqual(planStarts(queued, 0, 3, pacer, 0), { start: ["c", "e", "f"], held: 3 });
});

test("planStarts hands out only the slots there are", () => {
  const pacer = createPacer(SMALL, 0);
  pacer.take(0);
  pacer.take(0);
  const queued = [yt("a"), yt("b"), yt("c"), yt("d")];
  assert.deepEqual(planStarts(queued, 0, 10, pacer, 0), { start: ["a"], held: 3 });
  // A slot that comes back later goes to the first one in line.
  assert.deepEqual(planStarts(queued.slice(1), 1, 10, pacer, 1000), { start: ["b"], held: 2 });
});

test("planStarts asks for a slot only until one is refused", () => {
  let asked = 0;
  const empty: Pacer = {
    ...createPacer(SMALL, 0),
    take: () => {
      asked++;
      return false;
    },
  };
  const queued = [yt("a"), other("b"), yt("c"), yt("d"), yt("e")];
  assert.deepEqual(planStarts(queued, 0, 10, empty, 0), { start: ["b"], held: 4 });
  // The YouTube jobs behind the first one are counted as held without asking again.
  assert.equal(asked, 1);
});

test("planStarts starts no YouTube job during a hold, and others as usual", () => {
  const pacer = createPacer(DEFAULT_PACE, 0);
  pacer.refused(0);
  assert.deepEqual(planStarts([yt("a"), other("b"), yt("c")], 0, 3, pacer, 0), { start: ["b"], held: 2 });
  assert.deepEqual(planStarts([], 0, 3, pacer, 0), { start: [], held: 0 });
});

test("isYouTubeRefusal knows the three refusals", () => {
  assert.equal(
    isYouTubeRefusal(
      "[youtube] aqz-KE-bpKQ: This content isn't available, try again later. The current session has been rate-limited by YouTube for up to an hour.",
    ),
    true,
  );
  // yt-dlp prints a typographic apostrophe in this one.
  assert.equal(
    isYouTubeRefusal("[youtube] aqz-KE-bpKQ: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies"),
    true,
  );
  assert.equal(isYouTubeRefusal("Sign in to confirm you're not a bot"), true);
  assert.equal(isYouTubeRefusal("unable to download video data: HTTP Error 429: Too Many Requests"), true);
});

test("isYouTubeRefusal leaves ordinary errors alone", () => {
  assert.equal(isYouTubeRefusal("[youtube] aqz-KE-bpKQ: Video unavailable. This video is private"), false);
  assert.equal(isYouTubeRefusal("unable to download video data: HTTP Error 403: Forbidden"), false);
  assert.equal(isYouTubeRefusal("Sign in to confirm your age. This video may be inappropriate for some users."), false);
  assert.equal(isYouTubeRefusal("Not enough free disk space"), false);
  assert.equal(isYouTubeRefusal(""), false);
});
