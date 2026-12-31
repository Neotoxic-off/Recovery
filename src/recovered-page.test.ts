import { describe, expect, it } from "vitest";
import type { EvidenceCheck } from "./backend";
import { describeCheck } from "./recovered-page";

const CHECK: EvidenceCheck = {
  signer: "thisComputer",
  publicKey: "ab12",
  intact: 14,
  changed: [],
  missing: [],
};

describe("describeCheck", () => {
  it("passes when everything matches the record of this computer", () => {
    const { state, title, details } = describeCheck(CHECK);
    expect(state).toBe("passed");
    expect(title).toBe("Passed: 14 files match the record signed on this computer.");
    expect(details).toEqual(["Public key: ab12"]);
  });

  it("does not pass a record signed with an unknown key", () => {
    expect(describeCheck({ ...CHECK, signer: "anotherComputer" }).state).toBe("unknown");
  });

  it("fails when files changed or are missing, and names them", () => {
    const { state, title, details } = describeCheck({
      ...CHECK,
      changed: ["a.jpg"],
      missing: ["b.jpg", "c.jpg"],
    });
    expect(state).toBe("failed");
    expect(title).toBe("Failed: 1 file changed, 2 missing. The record itself is intact.");
    expect(details.slice(0, 2)).toEqual(["Changed: a.jpg", "Missing: b.jpg, c.jpg"]);
  });

  it("fails a record that nobody signed even when the files match", () => {
    expect(describeCheck({ ...CHECK, signer: "nobody" }).state).toBe("failed");
  });
});
