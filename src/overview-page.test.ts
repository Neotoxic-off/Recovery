import { describe, expect, it } from "vitest";
import type { Drive } from "./backend";
import { advise, describeOutcome, nextStep, type Outcome } from "./overview-page";

const DRIVE: Drive = {
  letter: "E",
  label: "Card",
  filesystem: "exFAT",
  size: 1000,
  free: 500,
  isSsd: false,
  isSystem: false,
};

const outcome = (changes: Partial<Outcome>): Outcome => ({
  title: "Quick scan complete",
  files: 0,
  recoverable: 0,
  completed: "quick",
  skipped: 0,
  ...changes,
});

describe("advise", () => {
  it("mentions the Recycle Bin only for NTFS", () => {
    expect(advise(DRIVE).join(" ")).not.toContain("Recycle Bin");
    expect(advise({ ...DRIVE, filesystem: "NTFS" }).join(" ")).toContain("Recycle Bin");
  });

  it("says that scans of the Windows drive are not saved automatically", () => {
    expect(advise(DRIVE).join(" ")).not.toContain("Save Scan");
    expect(advise({ ...DRIVE, isSystem: true }).join(" ")).toContain("Save Scan");
  });
});

describe("describeOutcome", () => {
  it.each([
    [outcome({}), "Try Deep Scan"],
    [outcome({ completed: "deep" }), "check your backups"],
    [outcome({ title: "Deep scan stopped", completed: null }), "Deep scan stopped. 0 files found."],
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

describe("nextStep", () => {
  it.each([
    [outcome({ files: 1 }), "show-files"],
    [outcome({}), "deep-scan"],
    [outcome({ completed: "deep" }), "quick-scan"],
    [outcome({ completed: null }), "quick-scan"],
  ] as const)("suggests a button for %o", (given, expected) => {
    expect(nextStep(given)).toBe(expected);
  });
});
