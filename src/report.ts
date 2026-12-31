import type { RecoveredFile } from "./backend";
import { CONDITION_NAMES, explainCondition, ORIGIN_NAMES } from "./text";

export interface Recovery {
  readonly source: string;
  readonly destination: string;
  readonly date: Date;
  readonly files: readonly RecoveredFile[];
}

const SECTOR_LENGTH = 512;
const COLUMNS = [
  "Name",
  "Recovered path",
  "SHA-256",
  "Size (bytes)",
  "Modified (UTC)",
  "Condition",
  "Original folder",
  "Found by",
  "First sector",
  "Fragments",
  "Source",
  "Recovered at (UTC)",
  "Unreadable bytes",
  "Check",
  "Kind of copy",
  "Taken",
  "Camera",
  "Latitude",
  "Longitude",
];

/** A derived picture must never pass for the original. */
export const COPY_NAMES: Readonly<Record<RecoveredFile["copy"], string>> = {
  original: "Original bytes",
  preview: "Preview found inside the photo",
  rebuilt: "Rebuilt video, picture only",
};

/** Names come from the scanned disk: spreadsheets would run one starting like a formula. */
function cell(value: string | number): string {
  if (typeof value === "number") return `"${String(value)}"`;
  const text = value;
  const safe = /^[=+\-@\t\r]/u.test(text) ? `'${text}` : text;
  return `"${safe.replaceAll('"', '""')}"`;
}

/** The evidence record saved with recovered files, as CSV. */
export function buildReport({ source, date, files }: Recovery): string {
  const rows = files.map((file) => [
    file.name,
    file.path,
    file.sha256,
    file.size,
    modifiedOf(file),
    CONDITION_NAMES[file.condition],
    file.folder,
    ORIGIN_NAMES[file.origin],
    file.position === null ? "" : Math.floor(file.position / SECTOR_LENGTH),
    file.fragments,
    source,
    date.toISOString(),
    file.unreadableBytes,
    explainCondition(file),
    COPY_NAMES[file.copy],
    file.metadata.taken ?? "",
    file.metadata.camera ?? "",
    ...(file.metadata.place ?? ["", ""]),
  ]);
  const lines = [COLUMNS, ...rows].map((row) => row.map(cell).join(","));
  // The leading mark tells Excel that the text is UTF-8.
  return `\uFEFF${lines.join("\r\n")}\r\n`;
}

/** ISO 8601, without the final Z when the time zone is unknown. */
function modifiedOf({ modified, modifiedIsLocal }: RecoveredFile): string {
  if (modified === null) return "";
  const text = new Date(modified).toISOString();
  return modifiedIsLocal ? text.slice(0, -1) : text;
}
