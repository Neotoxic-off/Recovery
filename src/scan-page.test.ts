import { describe, expect, it } from "vitest";
import { describeOutcome, followUp, type Outcome } from "./scan-page";

const outcome = (changes: Partial<Outcome>): Outcome => ({
  title: "Quick scan complete",
  files: 0,
  recoverable: 0,
  completed: "quick",
  skipped: 0,
  ...changes,
});

describe("describeOutcome", () => {
  it.each([
    [outcome({}), "Try Deep Scan"],
    [outcome({ completed: "deep" }), "check your backups"],
    [outcome({ title: "Deep scan stopped", completed: null }), "Deep scan stopped. 0 files found."],
    [outcome({ completed: "comparison" }), "choose an earlier date"],
    [outcome({ files: 3 }), "the content is gone"],
  ])("explains %o", (given, expected) => {
    expect(describeOutcome(given)).toContain(expected);
  });

  it("counts the files it had to skip", () => {
    const text = describeOutcome(outcome({ files: 1, recoverable: 1, skipped: 2 }));
    expect(text).toContain("2 compressed or encrypted files skipped.");
  });

  it("only counts when files can be recovered", () => {
    const text = describeOutcome(outcome({ files: 3, recoverable: 1 }));
    expect(text).toBe("Quick scan complete. 3 files found.");
  });
});

describe("followUp", () => {
  it("offers a deep scan of a drive until one is complete", () => {
    expect(followUp(outcome({ files: 1 }), true, false).canGoDeeper).toBe(true);
    expect(followUp(outcome({ completed: "deep" }), true, false).canGoDeeper).toBe(false);
    expect(followUp(outcome({}), false, false).canGoDeeper).toBe(false);
  });

  it("offers to resume rather than to start again", () => {
    const follow = followUp(outcome({ completed: null }), true, true);
    expect(follow).toEqual({ canResume: true, canGoDeeper: false, isDeeperBetter: false });
  });

  it("recommends a deep scan only when nothing was found", () => {
    expect(followUp(outcome({}), true, false).isDeeperBetter).toBe(true);
    expect(followUp(outcome({ files: 1 }), true, false).isDeeperBetter).toBe(false);
  });
});
