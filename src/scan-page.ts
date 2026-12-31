import type { Depth, ExtensionStats, Figures, Kind, ScanUpdate, Stage, Subject } from "./backend";
import { DiskMap } from "./disk-map";
import { byId, create, onClick, setText } from "./dom";
import { colorOf, conditionTotal, extensionTotal, segments, type Segment, sum } from "./stats";
import { Sunburst } from "./sunburst";
import { count, formatDuration, formatNumber, formatSize } from "./text";

/** Too early, the speed is not stable enough to announce a time left. */
const MIN_ELAPSED_MS = 5000;
const STAGE_NAMES: Readonly<Record<Stage, string>> = {
  index: "Reading the file index",
  check: "Checking file contents",
  search: "Searching free space",
};

export type ScanState = "scanning" | "done";

export interface ScanPageEvents {
  readonly onDeepScan: () => Promise<void>;
  readonly onStop: () => Promise<void>;
  readonly onResume: () => Promise<void>;
  readonly onSave: () => Promise<void>;
  readonly onExplore: (kind: Kind, extension: string) => void;
}

/** The drive and what a scan found on it, in figures only. */
export class ScanPage {
  private readonly page = byId("page-scan", HTMLElement);
  private readonly rows = byId("extension-rows", HTMLTableSectionElement);
  private readonly progress = byId("progress", HTMLProgressElement);
  private readonly stop = byId("stop", HTMLButtonElement);
  private readonly save = byId("save-case", HTMLButtonElement);
  private readonly resume = byId("resume", HTMLButtonElement);
  private readonly deepScan = byId("deep-scan", HTMLButtonElement);
  private readonly map = new DiskMap();
  private readonly sunburst: Sunburst;
  private state: ScanState = "scanning";
  private stage: Stage = "index";
  private stats: readonly ExtensionStats[] = [];
  private stageStartedAt = 0;

  constructor(private readonly events: ScanPageEvents) {
    const chart = this.page.querySelector<SVGSVGElement>("#sunburst");
    if (chart === null) throw new Error("#sunburst is missing from index.html");
    this.sunburst = new Sunburst(chart, {
      onHover: showDetail,
      onChoose: ({ kind, extension }): void => {
        this.explore(kind, extension);
      },
    });
    onClick(this.deepScan, events.onDeepScan);
    onClick(this.stop, events.onStop);
    onClick(this.resume, events.onResume);
    onClick(this.save, events.onSave);
  }

  start({ name, details }: Subject): void {
    this.setState("scanning");
    this.stage = "index";
    this.stageStartedAt = performance.now();
    setText("source-name", name);
    setText("source-details", details);
    setText("scan-status", "Opening the drive");
    this.map.show([], 0);
    this.progress.removeAttribute("value");
    this.showStats([]);
  }

  update({ stage, done, total, ...figures }: ScanUpdate): void {
    if (stage !== this.stage) {
      this.stage = stage;
      this.stageStartedAt = performance.now();
    }
    this.progress.value = total === 0 ? 0 : done / total;
    const percent = String(Math.floor(this.progress.value * 100));
    setText("scan-status", `${STAGE_NAMES[stage]}, ${percent}%${this.timeLeft(done, total)}`);
    // Screen readers hear one step in ten, not every update.
    setText("scan-announcement", `${STAGE_NAMES[stage]}, ${percent.slice(0, -1)}0%`);
    this.showFigures(figures);
  }

  finish(status: string, { canResume, canGoDeeper, isDeeperBetter }: Follow): void {
    this.setState("done");
    this.resume.hidden = !canResume;
    this.deepScan.hidden = !canGoDeeper;
    this.deepScan.classList.toggle("primary", isDeeperBetter);
    this.showStats(this.stats);
    setText("scan-status", status);
    setText("scan-announcement", status);
  }

  showResult({ name, details }: Subject, figures: Figures): void {
    setText("source-name", name);
    setText("source-details", details);
    this.showFigures(figures);
  }

  private showFigures({ sourceSize, stats, cells }: Figures): void {
    this.showStats(stats);
    this.map.show(cells, sourceSize);
  }

  private setState(state: ScanState): void {
    this.state = state;
    const isScanning = state === "scanning";
    this.progress.hidden = !isScanning;
    this.stop.hidden = !isScanning;
    this.save.hidden = isScanning;
    this.resume.hidden = isScanning;
    this.deepScan.hidden = isScanning;
    showDetail(null);
  }

  private explore(kind: Kind, extension: string): void {
    if (this.state === "done") this.events.onExplore(kind, extension);
  }

  private showStats(stats: readonly ExtensionStats[]): void {
    this.stats = stats;
    const total = sum(stats.map(extensionTotal));
    setText("stat-size", formatSize(total.size));
    for (const condition of ["good", "partial", "lost"] as const) {
      setText(`stat-${condition}`, formatNumber(conditionTotal(stats, condition).files));
    }
    setText("center-value", formatNumber(total.files));
    setText("center-label", total.files === 1 ? "file found" : "files found");
    this.sunburst.show(segments(stats));
    const sorted = stats.toSorted((a, b) => extensionTotal(b).files - extensionTotal(a).files);
    this.rows.replaceChildren(...sorted.map((row) => this.row(row, colorOf(stats, row))));
  }

  private row(stats: ExtensionStats, color: string): HTMLTableRowElement {
    const { files, size } = extensionTotal(stats);
    const swatch = create("span", "swatch");
    swatch.style.background = color;
    const name = create("button", "link", swatch, stats.extension.toUpperCase());
    name.type = "button";
    name.disabled = this.state !== "done";
    onClick(name, () => {
      this.explore(stats.kind, stats.extension);
    });
    const cells = [
      stats.kind === "image" ? "Photo" : "Video",
      formatNumber(files),
      formatSize(size),
      formatNumber(stats.good.files),
      formatNumber(stats.partial.files),
      formatNumber(stats.lost.files),
    ];
    return create("tr", "", create("td", "", name), ...cells.map((text) => create("td", "", text)));
  }

  private timeLeft(done: number, total: number): string {
    const elapsed = performance.now() - this.stageStartedAt;
    if (elapsed < MIN_ELAPSED_MS || done === 0) return "";
    return `, about ${formatDuration((elapsed / 1000) * (total / done - 1))} left`;
  }
}

function showDetail(segment: Segment | null): void {
  byId("detail", HTMLElement).hidden = segment === null;
  if (segment === null) return;
  setText("detail-label", segment.label);
  setText("detail-files", count(segment.tally.files, "file"));
  const share = ((segment.end - segment.start) * 100).toFixed(1);
  setText("detail-share", `${formatSize(segment.tally.size)}, ${share}% of files found`);
}

export type Completed = Depth | "comparison";

export interface Outcome {
  /** `Quick scan complete`. */
  readonly title: string;
  readonly files: number;
  /** Files with content left. */
  readonly recoverable: number;
  /** Compressed or encrypted, so impossible to read. */
  readonly skipped: number;
  /** `null` when stopped or opened from a file. */
  readonly completed: Completed | null;
}

export function describeOutcome(outcome: Outcome): string {
  const { skipped } = outcome;
  const found = describeFound(outcome);
  return skipped === 0
    ? found
    : `${found} ${count(skipped, "compressed or encrypted file")} skipped.`;
}

function describeFound({ title, files, recoverable, completed }: Outcome): string {
  if (files === 0 && completed === "quick") {
    return "No deleted photos or videos in the file index. Try Deep Scan: it searches free space and can take hours.";
  }
  if (files === 0 && completed === "deep") {
    return "No photos or videos found. They may have been overwritten or erased: check your backups, cloud storage and other cards.";
  }
  if (files === 0 && completed === "comparison") {
    return "No missing file found by name, size and date. If the files were deleted before then, go back and choose an earlier date.";
  }
  const found = `${title}. ${count(files, "file")} found.`;
  return files > 0 && recoverable === 0
    ? `${found} Only their names are left: the content is gone.`
    : found;
}

/** What can be done after a scan, besides choosing files. */
export interface Follow {
  readonly canResume: boolean;
  readonly canGoDeeper: boolean;
  /** Nothing else is left to try. */
  readonly isDeeperBetter: boolean;
}

export function followUp(
  { files, completed }: Outcome,
  isDrive: boolean,
  canResume: boolean,
): Follow {
  const canGoDeeper = isDrive && !canResume && completed !== "deep";
  return { canResume, canGoDeeper, isDeeperBetter: canGoDeeper && files === 0 };
}
