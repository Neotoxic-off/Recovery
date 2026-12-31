import { expect, it } from "vitest";
import type { Drive } from "./backend";
import { findProblem, type Load } from "./destination-page";

const DRIVE: Drive = {
  letter: "E",
  label: "Backup",
  filesystem: "NTFS",
  size: 1000,
  free: 500,
  isSsd: false,
  isSystem: false,
};
const load = (size: number, letter: string | null): Load => ({
  files: 1,
  size,
  source: "Card",
  letter,
});

it("refuses the drive the files come from", () => {
  expect(findProblem("e:\\Photos", load(1, "E"), [DRIVE])?.isBlocking).toBe(true);
});

it("warns about a drive that looks too full, without blocking", () => {
  expect(findProblem("E:\\", load(501, "D"), [DRIVE])?.isBlocking).toBe(false);
});

it.each([
  ["enough space", "E:\\Photos", load(500, "D")],
  ["an unknown drive", "Z:\\Photos", load(501, "D")],
  ["a network folder", "\\\\server\\share", load(501, null)],
])("accepts %s", (_, folder, given) => {
  expect(findProblem(folder, given, [DRIVE])).toBeNull();
});
