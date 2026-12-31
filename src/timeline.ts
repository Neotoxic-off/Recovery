export interface Point {
  /** Percentage of the line, from its oldest end. */
  readonly position: number;
  /** Whether there is room for its date. */
  readonly isLabelled: boolean;
}

/** The rest of the line belongs to today. */
const LAST_POSITION = 88;
/** Close points are spread out, to stay easy to click. */
const MIN_GAP = 3;
const LABEL_WIDTH = 15;

/** Places `times`, oldest first, on a line ending now. Distances follow the dates where they can. */
export function placePoints(times: readonly number[], now: number): Point[] {
  const oldest = times[0] ?? now;
  const span = Math.max(1, now - oldest);
  const positions: number[] = [];
  for (const time of times) {
    const wanted = ((time - oldest) / span) * LAST_POSITION;
    positions.push(Math.max(wanted, (positions.at(-1) ?? -MIN_GAP) + MIN_GAP));
  }
  const scale = Math.min(1, LAST_POSITION / Math.max(1, positions.at(-1) ?? 0));
  let labelled = -LABEL_WIDTH;
  return positions.map((spread) => {
    const position = spread * scale;
    const isLabelled = position - labelled >= LABEL_WIDTH;
    if (isLabelled) labelled = position;
    return { position, isLabelled };
  });
}

const relativeFormat = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
const DAY = 86_400_000;

/** `3 days ago`, `2 months ago`. */
export function formatAge(time: number, now: number): string {
  const days = Math.floor((now - time) / DAY);
  if (days < 60) return relativeFormat.format(-days, "day");
  if (days < 730) return relativeFormat.format(-Math.floor(days / 30.44), "month");
  return relativeFormat.format(-Math.floor(days / 365.25), "year");
}
