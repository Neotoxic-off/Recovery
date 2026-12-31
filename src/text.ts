import type { Condition, Drive, Flaw, FoundFile, Gap, Metadata, Origin } from "./backend";

const UNITS = ["bytes", "KB", "MB", "GB", "TB"] as const;
const dateFormat = new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" });
const dayFormat = new Intl.DateTimeFormat("en", { dateStyle: "medium" });
const numberFormat = new Intl.NumberFormat("en");

export function formatSize(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 999.5 && unit < UNITS.length - 1) {
    value /= 1000;
    unit += 1;
  }
  const digits = value < 10 && unit > 0 ? 1 : 0;
  return `${value.toLocaleString("en", { maximumFractionDigits: digits })} ${UNITS[unit] ?? ""}`;
}

/** `Photos (E:)` */
export function driveName({ label, letter }: Drive): string {
  return `${label === "" ? "Untitled" : label} (${letter}:)`;
}

export function formatDuration(seconds: number): string {
  if (seconds < 60) return "less than a minute";
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${String(minutes)} min`;
  return `${String(Math.floor(minutes / 60))} hr ${String(minutes % 60)} min`;
}

/** Lowercase extension, or an empty text. */
export function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot < 0 ? "" : name.slice(dot + 1).toLowerCase();
}

export const CONDITION_NAMES: Readonly<Record<Condition, string>> = {
  good: "Good",
  partial: "Damaged",
  lost: "Lost",
};

export const ORIGIN_NAMES: Readonly<Record<Origin, string>> = {
  filesystem: "File index",
  signature: "Content signature",
  snapshot: "Windows snapshot",
  thumbnail: "Windows thumbnail cache",
};

export function formatPlace(place: Metadata["place"]): string {
  return place === null ? "Unknown" : place.map((degrees) => degrees.toFixed(5)).join(", ");
}

export function describeGap({ folder, first, last, count: missing }: Gap): string {
  const names = first === last ? first : `${first} to ${last}`;
  return `${names} (${count(missing, "number")}) in \\${folder}`;
}

const FLAW_REASONS: Readonly<Record<Flaw, string>> = {
  overwritten: "Another file has overwritten it",
  partlyOverwritten: "Another file has overwritten part of it",
  erased: "Its place on the disk is blank",
  replaced: "Its place on the disk holds something else",
  incomplete: "The end of the file is missing",
  doubtful: "This place on the disk may hold another deleted file. Check the picture",
  reassembled: "Joined from two places on the disk without the file index. Check the picture",
  unrecognized: "Recovery cannot check this format: open the copy to be sure",
};

/** One or two words for lists: the full check wins over the first impression. */
export function describeCondition({ condition, flaw, verdict }: FoundFile): string {
  // A sound picture can still be the wrong one.
  if (flaw === "doubtful") return "Doubtful";
  if (flaw === "unrecognized") return "Not checked";
  if (flaw === "reassembled") return "Reassembled";
  if (verdict?.state === "verified") return "Verified";
  if (verdict?.state !== "damaged" || verdict.intactPercent === null) {
    return CONDITION_NAMES[condition];
  }
  return `${String(verdict.intactPercent)}% intact`;
}

/** Why the condition is what it is. */
export function explainCondition({ flaw, verdict }: FoundFile): string {
  if (flaw === "doubtful" || flaw === "reassembled") return FLAW_REASONS[flaw];
  switch (verdict?.state) {
    case "verified":
      return "Read to the end without an error";
    case "consistent":
      return "Every frame is in place; the picture itself was not decoded";
    case "damaged":
      return flaw === null ? "The content stops making sense" : FLAW_REASONS[flaw];
    case "unchecked":
      return flaw === null ? "This format has no full check" : FLAW_REASONS[flaw];
    case undefined:
      return flaw === null ? "No sign of damage, not fully checked" : FLAW_REASONS[flaw];
  }
}

const relativeFormat = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
const DAY = 86_400_000;

/** `3 days ago`, `2 months ago`. */
export function formatAge(time: number, now: number): string {
  const days = Math.floor((now - time) / DAY);
  if (days < 60) return relativeFormat.format(-days, "day");
  if (days < 730) return relativeFormat.format(-Math.floor(days / 30.44), "month");
  return relativeFormat.format(-Math.floor(days / 365.25), "year");
}

const clockFormat = new Intl.DateTimeFormat("en", {
  dateStyle: "medium",
  timeStyle: "short",
  timeZone: "UTC",
});

/** Memory cards keep the time of the camera without its zone: it is shown as written. */
export function formatModified(file: Pick<FoundFile, "modified" | "modifiedIsLocal">): string {
  if (file.modified === null) return "";
  return (file.modifiedIsLocal ? clockFormat : dateFormat).format(file.modified);
}

export const formatDate = (milliseconds: number): string => dateFormat.format(milliseconds);
export const formatDay = (milliseconds: number): string => dayFormat.format(milliseconds);
export const formatNumber = (value: number): string => numberFormat.format(value);

/** `count(2, "file")` gives "2 files". */
export function count(value: number, singular: string): string {
  return `${formatNumber(value)} ${singular}${value === 1 ? "" : "s"}`;
}
