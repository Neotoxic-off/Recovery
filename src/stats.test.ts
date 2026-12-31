import { describe, expect, it } from "vitest";
import type { ExtensionStats } from "./backend";
import { colorOf, conditionTotal, segments } from "./stats";

const none = { files: 0, size: 0 };
const jpg: ExtensionStats = {
  extension: "jpg",
  kind: "image",
  good: { files: 2, size: 20 },
  partial: none,
  lost: { files: 1, size: 5 },
};
const mp4: ExtensionStats = {
  extension: "mp4",
  kind: "video",
  good: none,
  partial: { files: 1, size: 100 },
  lost: none,
};
const png: ExtensionStats = { ...jpg, extension: "png" };

describe("segments", () => {
  it("is empty before anything is found", () => {
    expect(segments([])).toEqual([]);
  });

  it("nests conditions in extensions in kinds, whatever the order found", () => {
    const rings = segments([mp4, jpg]).map(({ condition, label, start, end }) => [
      condition,
      label,
      start,
      end,
    ]);
    expect(rings).toEqual([
      ["good", "JPG, good", 0, 0.5],
      ["lost", "JPG, lost", 0.5, 0.75],
      [null, "JPG", 0, 0.75],
      [null, "Photos", 0, 0.75],
      ["partial", "MP4, damaged", 0.75, 1],
      [null, "MP4", 0.75, 1],
      [null, "Videos", 0.75, 1],
    ]);
  });
});

describe("colorOf", () => {
  it("does not change when more extensions are found", () => {
    expect(colorOf([jpg, mp4, png], jpg)).toBe(colorOf([jpg], jpg));
    expect(colorOf([jpg, png], png)).not.toBe(colorOf([jpg, png], jpg));
  });
});

describe("conditionTotal", () => {
  it("adds files and sizes over extensions", () => {
    expect(conditionTotal([jpg, mp4, png], "lost")).toEqual({ files: 2, size: 10 });
  });
});
