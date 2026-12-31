import { describe, expect, it } from "vitest";
import { largestPitch } from "./disk-map";

describe("largestPitch", () => {
  it.each([
    [100, 10, 10, 10],
    [99, 10, 10, 9],
    [964, 96, 2400, 6],
    [10, 10, 5000, 1],
  ])("fits a %i by %i area holding %i cells", (width, height, count, expected) => {
    expect(largestPitch(width, height, count)).toBe(expected);
  });
});
