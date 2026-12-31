import { describe, expect, it } from "vitest";
import { formatAge, placePoints } from "./timeline";

const DAY = 86_400_000;

describe("placePoints", () => {
  it("follows the dates", () => {
    const positions = placePoints([0, 50, 100], 200).map(({ position }) => position);
    expect(positions).toEqual([0, 22, 44]);
  });

  it("keeps close points apart, in order and before today", () => {
    const times = Array.from({ length: 40 }, (_, index) => 1000 + index);
    const positions = placePoints(times, 1040).map(({ position }) => position);
    expect(positions.every((position, index) => position > (positions[index - 1] ?? -1))).toBe(
      true,
    );
    expect(positions.at(-1)).toBeLessThanOrEqual(88);
  });

  it("only labels points that have room", () => {
    const labels = placePoints([0, 1, 2, 100], 200).map(({ isLabelled }) => isLabelled);
    expect(labels).toEqual([true, false, false, true]);
  });

  it("accepts no point, or one made now", () => {
    expect(placePoints([], 5)).toEqual([]);
    expect(placePoints([5], 5)).toEqual([{ position: 0, isLabelled: true }]);
  });
});

describe("formatAge", () => {
  it.each([
    [0, "today"],
    [1, "yesterday"],
    [12, "12 days ago"],
    [92, "3 months ago"],
    [800, "2 years ago"],
  ])("%i days", (days, expected) => {
    expect(formatAge(0, days * DAY)).toBe(expected);
  });
});
