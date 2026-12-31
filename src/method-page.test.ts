import { describe, expect, it } from "vitest";
import type { Drive } from "./backend";
import { advise } from "./method-page";

const DRIVE: Drive = {
  letter: "E",
  label: "Card",
  filesystem: "exFAT",
  size: 1000,
  free: 500,
  isSsd: false,
  isSystem: false,
};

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
