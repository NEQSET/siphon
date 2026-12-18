// Keeps Siphon from asking YouTube for too much at once. YouTube blocks a
// connection that fetches many videos in a short time, so starts are handed
// out like tokens from a bucket: a number of them straight away, the rest at
// a steady trickle. If YouTube refuses anyway, everything waits for a while.
//
// Nothing in here reads the clock or touches the window; the caller passes
// the time in, which is what lets the tests run it through hours in an instant.

export interface PaceConfig {
  /** How many YouTube videos may start back to back before the slowing begins. */
  capacity: number;
  /** One more start is allowed each time this much time has passed. */
  refillMs: number;
  /** How long YouTube is left alone after it refuses a request. */
  pauseMs: number;
}

/** Twenty at once, then two a minute; a quarter of an hour of quiet after a refusal. */
export const DEFAULT_PACE: PaceConfig = { capacity: 20, refillMs: 30_000, pauseMs: 15 * 60_000 };

/** Why nothing is starting: a pause that ends by itself, or a stop that waits for the user. */
export type Hold = null | { until: number } | { stopped: true };

export interface Pacer {
  /** One start slot for one YouTube video; false when none is free or a hold applies. */
  take(now: number): boolean;
  /** Whole slots free right now (0 during a hold). */
  available(now: number): number;
  /** 0 when a slot is free; Infinity while stopped. */
  msUntilNext(now: number): number;
  /** YouTube refused a request. */
  refused(now: number): void;
  /** A YouTube video got through. */
  succeeded(): void;
  hold(now: number): Hold;
  /** The user pressed "try now". */
  resumeNow(now: number): void;
}

/** `now` is any clock that only moves forward, in milliseconds (the window passes performance.now()). */
export function createPacer(config: PaceConfig, now: number): Pacer {
  /** The latest time seen; a clock that jumps back is simply ignored until it catches up. */
  let clock = now;
  let slots = config.capacity;
  /** When the next slot comes back. Only means something while the bucket is not full. */
  let nextSlotAt = now + config.refillMs;
  /** End of the pause that follows a refusal. */
  let pausedUntil: number | null = null;
  /** YouTube refused again straight after a pause: wait for the user instead of knocking on. */
  let stopped = false;
  /** A refusal has happened and no video has got through since. */
  let refusedLately = false;

  function advance(to: number) {
    if (to > clock) clock = to;
    // Slots come back for time that has really passed, however rarely this is
    // called (timers run slow while the window is minimised).
    while (slots < config.capacity && clock >= nextSlotAt) {
      slots++;
      nextSlotAt += config.refillMs;
    }
  }

  const paused = () => pausedUntil !== null && clock < pausedUntil;

  return {
    take(now) {
      advance(now);
      if (stopped || paused() || slots <= 0) return false;
      // A full bucket was earning nothing; the wait for the next slot starts here.
      if (slots >= config.capacity) nextSlotAt = clock + config.refillMs;
      slots--;
      return true;
    },

    available(now) {
      advance(now);
      return stopped || paused() ? 0 : slots;
    },

    msUntilNext(now) {
      advance(now);
      if (stopped) return Infinity;
      const forSlot = slots > 0 ? 0 : nextSlotAt - clock;
      const forPause = pausedUntil !== null && paused() ? pausedUntil - clock : 0;
      return Math.ceil(Math.max(forSlot, forPause));
    },

    refused(now) {
      advance(now);
      // Downloads that were already running when the pause began may be
      // refused too; that is the same trouble, not a new one.
      if (stopped || paused()) return;
      if (refusedLately) {
        // The pause is over and the very next answer is another refusal.
        stopped = true;
        pausedUntil = null;
      } else {
        refusedLately = true;
        pausedUntil = clock + config.pauseMs;
      }
    },

    succeeded() {
      refusedLately = false;
    },

    hold(now) {
      advance(now);
      if (stopped) return { stopped: true };
      if (pausedUntil !== null && paused()) return { until: pausedUntil };
      return null;
    },

    resumeNow(now) {
      advance(now);
      stopped = false;
      pausedUntil = null;
      refusedLately = false;
    },
  };
}

/** The ways yt-dlp words "YouTube is turning this connection away". */
const REFUSALS = [
  /This content isn.?t available, try again later/i,
  // yt-dlp prints a typographic apostrophe here, hence the wildcard.
  /confirm you.?re not a bot/i,
  // What yt-dlp adds to YouTube's own words when the hourly limit is hit.
  /rate-limited by YouTube/i,
  /HTTP Error 429/i,
];

export function isYouTubeRefusal(error: string): boolean {
  return REFUSALS.some((wording) => wording.test(error));
}

/**
 * Which waiting downloads to start now. `queued` is in list order; `start`
 * holds the ids to start and `held` counts the YouTube downloads that had a
 * free place but no slot.
 */
export function planStarts(
  queued: { id: string; youtube: boolean }[],
  running: number,
  maxActive: number,
  pacer: Pacer,
  now: number,
): { start: string[]; held: number } {
  const start: string[] = [];
  let held = 0;
  for (const job of queued) {
    if (running + start.length >= maxActive) break;
    if (!job.youtube) {
      // Other sites are never slowed, even with YouTube downloads waiting ahead of them.
      start.push(job.id);
    } else if (held === 0 && pacer.take(now)) {
      start.push(job.id);
    } else {
      // Once one YouTube download has been turned down, the ones behind it need not ask.
      held++;
    }
  }
  return { start, held };
}
