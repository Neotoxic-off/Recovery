import { describe, expect, it } from "vitest";
import { openSteps, type Progress, stepBefore } from "./wizard";

const START: Progress = { hasMethod: false, hasScan: false, found: 0, chosen: 0, recovered: 0 };

describe("openSteps", () => {
  it("starts with the source only", () => {
    expect(openSteps(START)).toEqual(["source"]);
  });

  it("opens each step once the one before has an answer", () => {
    const progress = { hasMethod: true, hasScan: true, found: 9, chosen: 2, recovered: 0 };
    expect(openSteps(progress)).toEqual(["source", "method", "scan", "files", "destination"]);
  });

  it("keeps earlier recoveries at hand when a new scan starts", () => {
    expect(openSteps({ ...START, hasScan: true, recovered: 3 })).toContain("result");
  });
});

describe("stepBefore", () => {
  it("skips the steps that do not apply", () => {
    expect(stepBefore("scan", ["source", "scan"])).toBe("source");
    expect(stepBefore("scan", ["source", "method", "scan"])).toBe("method");
  });

  it("has nothing before the source", () => {
    expect(stepBefore("source", ["source", "method"])).toBeNull();
  });
});
