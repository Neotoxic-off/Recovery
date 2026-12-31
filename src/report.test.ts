import { describe, expect, it } from "vitest";
import type { RecoveredFile } from "./backend";
import { buildReport } from "./report";

const file: RecoveredFile = {
  id: 0,
  name: 'a "b".jpg',
  folder: "Été",
  kind: "image",
  size: 1234,
  modified: 0,
  modifiedIsLocal: false,
  condition: "good",
  flaw: null,
  verdict: null,
  metadata: { taken: null, camera: null, place: null },
  origin: "filesystem",
  position: 1024,
  fragments: 2,
  path: "E:\\out\\a.jpg",
  sha256: "abc",
  unreadableBytes: 512,
  copy: "original",
};

const report = (changes: Partial<RecoveredFile>): string[] => {
  const recovery = { source: "Disk", destination: "E:\\out", date: new Date(1000) };
  return buildReport({ ...recovery, files: [{ ...file, ...changes }] }).split("\r\n");
};

describe("buildReport", () => {
  it("writes one quoted row per file", () => {
    expect(report({})[1]).toBe(
      '"a ""b"".jpg","E:\\out\\a.jpg","abc","1234","1970-01-01T00:00:00.000Z","Good","Été","File index","2","2","Disk","1970-01-01T00:00:01.000Z","512","No sign of damage, not fully checked","Original bytes","","","",""',
    );
  });

  it("leaves unknown values empty", () => {
    expect(report({ modified: null, position: null })[1]).toContain('"1234","","Good"');
  });

  it("defuses names a spreadsheet would run as formulas", () => {
    expect(report({ name: "=cmd|x.jpg" })[1]).toMatch(/^"'=cmd/u);
  });

  it("tells derived copies apart and keeps southern places as numbers", () => {
    const metadata = { taken: "2024-05-12 14:30:05", camera: "=X", place: [-33.5, 151] } as const;
    expect(report({ copy: "preview", metadata })[1]).toMatch(
      /"Preview found inside the photo","2024-05-12 14:30:05","'=X","-33.5","151"$/u,
    );
  });
});
