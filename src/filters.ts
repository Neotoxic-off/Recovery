import type { Condition, FoundFile, Kind } from "./backend";
import { extensionOf } from "./text";

export const KIND_FILTERS = ["all", "image", "video"] as const satisfies readonly (Kind | "all")[];
export const CONDITION_FILTERS = [
  "recoverable",
  "good",
  "partial",
  "lost",
  "all",
] as const satisfies readonly (Condition | "recoverable" | "all")[];
export const COLUMNS = ["name", "extension", "size", "condition", "modified"] as const;

export type KindFilter = (typeof KIND_FILTERS)[number];
export type ConditionFilter = (typeof CONDITION_FILTERS)[number];
export type Column = (typeof COLUMNS)[number];

export interface Filters {
  readonly kind: KindFilter;
  readonly condition: ConditionFilter;
  /** Lowercase, or empty for all. */
  readonly extension: string;
  readonly search: string;
}

export interface Sort {
  readonly column: Column;
  readonly descending: boolean;
}

type Compare = (a: FoundFile, b: FoundFile) => number;

const collator = new Intl.Collator("en", { numeric: true });
const CONDITION_RANK: Readonly<Record<Condition, number>> = { good: 0, partial: 1, lost: 2 };

const COMPARE: Readonly<Record<Column, Compare>> = {
  name: (a, b) => collator.compare(a.name, b.name),
  extension: (a, b) => collator.compare(extensionOf(a.name), extensionOf(b.name)),
  size: (a, b) => a.size - b.size,
  condition: (a, b) => CONDITION_RANK[a.condition] - CONDITION_RANK[b.condition],
  modified: (a, b) => (a.modified ?? 0) - (b.modified ?? 0),
};

function matchesCondition(file: FoundFile, filter: ConditionFilter): boolean {
  if (filter === "all") return true;
  return filter === "recoverable" ? file.condition !== "lost" : file.condition === filter;
}

export function visibleFiles(
  files: readonly FoundFile[],
  filters: Filters,
  sort: Sort,
): FoundFile[] {
  const search = filters.search.trim().toLowerCase();
  const direction = sort.descending ? -1 : 1;
  return files
    .filter(
      (file) =>
        (filters.kind === "all" || file.kind === filters.kind) &&
        matchesCondition(file, filters.condition) &&
        (filters.extension === "" || extensionOf(file.name) === filters.extension) &&
        (search === "" || `${file.folder}\\${file.name}`.toLowerCase().includes(search)),
    )
    .sort((a, b) => direction * COMPARE[sort.column](a, b));
}
