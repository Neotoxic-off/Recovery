import type { Condition, ExtensionStats, Kind, Tally } from "./backend";
import { CONDITION_NAMES } from "./text";

const CONDITIONS: readonly Condition[] = ["good", "partial", "lost"];
const KINDS: readonly Kind[] = ["image", "video"];
const KIND_NAMES: Readonly<Record<Kind, string>> = { image: "Photos", video: "Videos" };

/** Colors of each kind, also used by the disk map. */
export const KIND_COLORS: Readonly<Record<Kind, string>> = { image: "#f29abf", video: "#f6cf9b" };

/** One color per extension, all pastel: pinks for photos, creams and greens for videos. */
const EXTENSION_COLORS: Readonly<Record<Kind, readonly [string, ...string[]]>> = {
  image: ["#f29abf", "#f7b7cf", "#dc8fc4", "#cf9fdc", "#f4a3a8", "#e6b8dd", "#c78aa8", "#f9cfdc"],
  video: ["#f6cf9b", "#f3b48c", "#efe0a2", "#cfdba0", "#a9d3b0", "#dba889", "#f8dfc0", "#bcc48f"],
};
/** The worse the condition, the more the color fades into the background. */
const CONDITION_OPACITY: Readonly<Record<Condition, number>> = {
  good: 0.7,
  partial: 0.45,
  lost: 0.25,
};

export interface Segment {
  readonly label: string;
  readonly tally: Tally;
  readonly color: string;
  readonly opacity: number;
  /** `null` for a whole extension or kind. */
  readonly condition: Condition | null;
  /** Fractions of a full turn. */
  readonly start: number;
  readonly end: number;
  readonly kind: Kind;
  /** Empty for a segment covering a whole kind. */
  readonly extension: string;
}

export function sum(tallies: readonly Tally[]): Tally {
  return tallies.reduce(
    (total, { files, size }) => ({ files: total.files + files, size: total.size + size }),
    { files: 0, size: 0 },
  );
}

export const extensionTotal = (stats: ExtensionStats): Tally =>
  sum(CONDITIONS.map((condition) => stats[condition]));

export const conditionTotal = (stats: readonly ExtensionStats[], condition: Condition): Tally =>
  sum(stats.map((extension) => extension[condition]));

/** Stable while a scan runs: extensions keep their order of discovery. */
export function colorOf(stats: readonly ExtensionStats[], extension: ExtensionStats): string {
  const colors = EXTENSION_COLORS[extension.kind];
  const position = stats.filter(({ kind }) => kind === extension.kind).indexOf(extension);
  return colors[position % colors.length] ?? colors[0];
}

/** Rings from the center: kind, extension, condition. Angles follow the number of files. */
export function segments(stats: readonly ExtensionStats[]): Segment[] {
  const total = sum(stats.map(extensionTotal)).files;
  if (total === 0) return [];
  const result: Segment[] = [];
  let before = 0;
  for (const kind of KINDS) {
    const kindStart = before;
    const extensions = stats.filter((extension) => extension.kind === kind);
    for (const extension of extensions) {
      const color = colorOf(stats, extension);
      const extensionStart = before;
      const label = extension.extension.toUpperCase();
      const common = { kind, extension: extension.extension };
      for (const condition of CONDITIONS) {
        const tally = extension[condition];
        if (tally.files === 0) continue;
        const start = before / total;
        before += tally.files;
        result.push({
          ...common,
          label: `${label}, ${CONDITION_NAMES[condition].toLowerCase()}`,
          tally,
          color,
          opacity: CONDITION_OPACITY[condition],
          condition,
          start,
          end: before / total,
        });
      }
      const tally = extensionTotal(extension);
      const [start, end] = [extensionStart / total, before / total];
      result.push({ ...common, label, tally, color, opacity: 0.92, condition: null, start, end });
    }
    if (before === kindStart) continue;
    result.push({
      kind,
      extension: "",
      label: KIND_NAMES[kind],
      tally: sum(extensions.map(extensionTotal)),
      color: KIND_COLORS[kind],
      opacity: 1,
      condition: null,
      start: kindStart / total,
      end: before / total,
    });
  }
  return result;
}
