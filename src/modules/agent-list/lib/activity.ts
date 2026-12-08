/** Consecutive one-second ticks of changing output that mean an agent works. */
export const ACTIVE_TICKS = 3;
/** Consecutive ticks without output after which a working agent has stopped. */
export const QUIET_TICKS = 4;
/** A starting agent draws its banner; that is not work. */
export const STARTUP_GRACE_MS = 6000;

export type ActivityTrack = {
  revision: number | null;
  active: number;
  quiet: number;
};

export const NEW_TRACK: ActivityTrack = { revision: null, active: 0, quiet: 0 };

/**
 * One tick of watching an agent that reports no state of its own. Output that
 * keeps changing means it works, a still screen means it stopped. A tick in
 * which the user typed counts for neither: the echo is output too.
 */
export function stepActivity(
  track: ActivityTrack,
  revision: number | null,
  typed: boolean,
): { track: ActivityTrack; verdict: "working" | "quiet" | null } {
  if (revision === null || track.revision === null || typed) {
    return { track: { ...track, revision }, verdict: null };
  }
  if (revision !== track.revision) {
    const active = track.active + 1;
    return {
      track: { revision, active, quiet: 0 },
      verdict: active >= ACTIVE_TICKS ? "working" : null,
    };
  }
  const quiet = track.quiet + 1;
  return {
    track: { revision, active: 0, quiet },
    verdict: quiet >= QUIET_TICKS ? "quiet" : null,
  };
}
