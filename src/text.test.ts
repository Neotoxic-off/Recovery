import { describe, expect, it } from "vitest";
import type { FoundFile } from "./backend";
import {
  count,
  describeCondition,
  describeGap,
  explainCondition,
  extensionOf,
  formatAge,
  formatDuration,
  formatModified,
  formatSize,
} from "./text";

describe("formatSize", () => {
  it.each([
    [0, "0 bytes"],
    [999, "999 bytes"],
    [1000, "1 KB"],
    [1550, "1.6 KB"],
    [999_999, "1 MB"],
    [382_000_000_000, "382 GB"],
    [10_000_695_029_760, "10 TB"],
    [5e15, "5,000 TB"],
  ])("writes %d bytes as %s", (bytes, expected) => {
    expect(formatSize(bytes)).toBe(expected);
  });
});

describe("formatDuration", () => {
  it.each([
    [59, "less than a minute"],
    [60, "1 min"],
    [3599, "1 hr 0 min"],
    [5400, "1 hr 30 min"],
  ])("writes %d seconds as %s", (seconds, expected) => {
    expect(formatDuration(seconds)).toBe(expected);
  });
});

describe("count", () => {
  it.each([
    [0, "0 files"],
    [1, "1 file"],
    [2000, "2,000 files"],
  ])("agrees with %d", (value, expected) => {
    expect(count(value, "file")).toBe(expected);
  });
});

describe("extensionOf", () => {
  it.each([
    ["IMG.old.JPG", "jpg"],
    ["README", ""],
    ["", ""],
  ])("reads %j as %j", (name, expected) => {
    expect(extensionOf(name)).toBe(expected);
  });
});

describe("condition texts", () => {
  const file: FoundFile = {
    id: 0,
    name: "a.jpg",
    folder: "",
    kind: "image",
    size: 1,
    modified: null,
    modifiedIsLocal: false,
    condition: "good",
    flaw: null,
    verdict: null,
    metadata: { taken: null, camera: null, place: null },
    origin: "filesystem",
    position: null,
    fragments: 1,
  };

  it.each<[Partial<FoundFile>, string, string]>([
    [{}, "Good", "No sign of damage, not fully checked"],
    [{ verdict: { state: "verified" } }, "Verified", "Read to the end without an error"],
    [
      { condition: "partial", verdict: { state: "damaged", intactPercent: 38 } },
      "38% intact",
      "The content stops making sense",
    ],
    [
      {
        condition: "partial",
        flaw: "incomplete",
        verdict: { state: "damaged", intactPercent: null },
      },
      "Damaged",
      "The end of the file is missing",
    ],
    [{ condition: "lost", flaw: "erased" }, "Lost", "Its place on the disk is blank"],
    [
      { condition: "partial", flaw: "doubtful", verdict: { state: "verified" } },
      "Doubtful",
      "This place on the disk may hold another deleted file. Check the picture",
    ],
  ])("for %j", (changes, condition, reason) => {
    expect(describeCondition({ ...file, ...changes })).toBe(condition);
    expect(explainCondition({ ...file, ...changes })).toBe(reason);
  });
});

describe("describeGap", () => {
  it.each([
    [
      { folder: "DCIM", first: "IMG_0412", last: "IMG_0431", count: 20 },
      "IMG_0412 to IMG_0431 (20 numbers) in \\DCIM",
    ],
    [
      { folder: "DCIM", first: "IMG_0412", last: "IMG_0412", count: 1 },
      "IMG_0412 (1 number) in \\DCIM",
    ],
  ])("names %j", (gap, expected) => {
    expect(describeGap(gap)).toBe(expected);
  });
});

describe("formatModified", () => {
  it("shows the time of a memory card as it was written", () => {
    const modified = Date.UTC(2026, 4, 12, 14, 30);
    expect(formatModified({ modified, modifiedIsLocal: true })).toBe("May 12, 2026, 2:30 PM");
  });

  it("shows nothing without a date", () => {
    expect(formatModified({ modified: null, modifiedIsLocal: false })).toBe("");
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
    expect(formatAge(0, days * 86_400_000)).toBe(expected);
  });
});
