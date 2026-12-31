import { describe, expect, it } from "vitest";
import { between, capsule } from "./sunburst";

describe("capsule", () => {
  const ring = { radius: 100, width: 20 };
  const ends = (path: string): readonly string[] =>
    /^M(\S+ \S+)A100 100 0 [01] 1 (\S+ \S+)$/u.exec(path)?.slice(1) ?? [];

  it("goes all the way round without closing on itself", () => {
    const { path, width } = capsule(ring, { start: 0, end: 1 });
    const [from, to] = ends(path);
    expect(from).toBeDefined();
    expect(from).not.toBe(to);
    expect(width).toBe(20);
  });

  it("keeps its round ends inside its share", () => {
    const [from, to] = ends(capsule(ring, { start: 0.25, end: 0.5 }).path);
    // Starts on the right, ends at the bottom: half a width and half a gap away from both.
    expect(Number(from?.split(" ")[1])).toBeCloseTo(11.5, 0);
    expect(Number(to?.split(" ")[0])).toBeCloseTo(11.5, 0);
  });

  it("shrinks to a dot that fits a tiny share", () => {
    const { width } = capsule(ring, { start: 0, end: 0.01 });
    expect(width).toBeGreaterThan(0);
    expect(width).toBeLessThan(0.01 * 2 * Math.PI * 100);
  });

  it("is invisible without a share", () => {
    expect(capsule(ring, { start: 0.3, end: 0.3 }).width).toBe(0);
  });
});

describe("between", () => {
  const [from, to] = [
    { start: 0, end: 0 },
    { start: 0.25, end: 0.75 },
  ];

  it("starts and ends exactly in place", () => {
    expect(between(from, to, 0)).toEqual(from);
    expect(between(from, to, 1)).toEqual(to);
  });

  it("covers most of the way early", () => {
    expect(between(from, to, 0.5).end).toBeGreaterThan(0.6);
  });
});
