import type {
  Depth,
  Diagnosis,
  Drive,
  ExtensionStats,
  Figures,
  Kind,
  ScanUpdate,
  Stage,
  Subject,
} from "./backend";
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

export type OverviewState = "idle" | "scanning" | "done";

export interface OverviewEvents {
  readonly onScan: (depth: Depth) => Promise<void>;
  readonly onStop: () => Promise<void>;
  readonly onResume: () => Promise<void>;
  readonly onSave: () => Promise<void>;
  readonly onImage: () => Promise<void>;
  readonly onExplore: (kind: Kind, extension: string) => void;
}

/** The drive and what a scan found on it, in figures only. */
export class OverviewPage {
  private readonly page = byId("page-overview", HTMLElement);
  private readonly rows = byId("extension-rows", HTMLTableSectionElement);
  private readonly progress = byId("progress", HTMLProgressElement);
  private readonly resume = byId("resume", HTMLButtonElement);
  private readonly map = new DiskMap();
  private readonly sunburst: Sunburst;
  private state: OverviewState = "idle";
  private stage: Stage = "index";
  private stats: readonly ExtensionStats[] = [];
  private stageStartedAt = 0;

  constructor(private readonly events: OverviewEvents) {
    const chart = this.page.querySelector<SVGSVGElement>("#sunburst");
    if (chart === null) throw new Error("#sunburst is missing from index.html");
    this.sunburst = new Sunburst(chart, {
      onHover: showDetail,
      onChoose: ({ kind, extension }): void => {
        this.explore(kind, extension);
      },
    });
    onClick(byId("quick-scan", HTMLButtonElement), () => events.onScan("quick"));
    onClick(byId("deep-scan", HTMLButtonElement), () => events.onScan("deep"));
    onClick(byId("stop", HTMLButtonElement), events.onStop);
    onClick(this.resume, events.onResume);
    onClick(byId("save-case", HTMLButtonElement), events.onSave);
    onClick(byId("create-image", HTMLButtonElement), events.onImage);
  }

  showDrive(drive: Drive): void {
    const used = drive.size - drive.free;
    this.setState("idle");
    setText("source-name", drive.label === "" ? "Untitled" : drive.label);
    setText("source-details", describeDrive(drive));
    setText("center-value", formatSize(drive.free));
    setText("center-label", "available");
    setText("scan-status", caution(drive));
    this.showStats([]);
    this.sunburst.showUsage(drive.size === 0 ? 0 : used / drive.size);
  }

  /** Another task uses the drive. */
  setBusy(isBusy: boolean): void {
    for (const button of this.page.querySelectorAll<HTMLButtonElement>(".scan-bar button")) {
      button.disabled = isBusy;
    }
  }

  /** Replaces the general advice with what this drive shows. */
  showDiagnosis({ erasedPercent }: Diagnosis): void {
    setText("scan-status", describeDiagnosis(erasedPercent));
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
    this.showFigures(figures);
  }

  finish(status: string, isResumable: boolean): void {
    this.setState("done");
    this.resume.hidden = !isResumable;
    this.showStats(this.stats);
    setText("scan-status", status);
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

  private setState(state: OverviewState): void {
    this.state = state;
    this.page.dataset["state"] = state;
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
    if (this.state !== "idle") {
      setText("center-value", formatNumber(total.files));
      setText("center-label", total.files === 1 ? "file found" : "files found");
      this.sunburst.show(segments(stats));
    }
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

export function describeDrive({ letter, filesystem, size, isSsd }: Drive): string {
  return `${letter}: ${filesystem}, ${formatSize(size)}${isSsd ? ", SSD" : ""}`;
}

function caution(drive: Drive): string {
  return drive.isSsd
    ? "Windows usually erases deleted files on an SSD soon after deletion, so expect fewer results."
    : "Avoid saving anything to this drive: new data can overwrite deleted files.";
}

export function describeDiagnosis(erasedPercent: number): string {
  const share = `${String(erasedPercent)}% of free space is already erased, judging by samples.`;
  if (erasedPercent >= 95) return `${share} A deep scan is unlikely to find much.`;
  if (erasedPercent >= 50) return `${share} A deep scan can only find files in the rest.`;
  return `${String(100 - erasedPercent)}% of free space still holds data, judging by samples. A deep scan has something to search.`;
}
