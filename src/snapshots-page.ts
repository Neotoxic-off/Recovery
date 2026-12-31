import type { Drive, ScanResult, ScanUpdate, Snapshot } from "./backend";
import { byId, create, icon, onClick, setText } from "./dom";
import { extensionTotal, sum } from "./stats";
import { count, driveName, formatDate, formatDay, formatNumber, formatSize } from "./text";
import { formatAge, placePoints } from "./timeline";

const STEPS = ["drive", "date", "results"] as const;
type Step = (typeof STEPS)[number];

const NEXT_LABELS: Readonly<Record<Step, string>> = {
  drive: "Continue",
  date: "Find Deleted Files",
  results: "Show Files",
};

export interface SnapshotsPageEvents {
  /** Compares the snapshot with the drive; `null` when that failed. */
  readonly onCompare: (
    snapshot: Snapshot,
    onUpdate: (update: ScanUpdate) => void,
  ) => Promise<ScanResult | null>;
  readonly onStop: () => Promise<void>;
  readonly onShowFiles: () => void;
}

/** Finds what was deleted since an earlier state of a drive, one question at a time. */
export class SnapshotsPage {
  private readonly page = byId("page-snapshots", HTMLElement);
  private readonly back = byId("wizard-back", HTMLButtonElement);
  private readonly next = byId("wizard-next", HTMLButtonElement);
  private readonly stop = byId("wizard-stop", HTMLButtonElement);
  private readonly progress = byId("wizard-progress", HTMLProgressElement);
  private step: Step = "drive";
  private snapshots: readonly Snapshot[] = [];
  private letter: string | null = null;
  private chosen: Snapshot | null = null;
  private filesFound = 0;
  private isBusy = false;
  private isComparing = false;

  constructor(private readonly events: SnapshotsPageEvents) {
    onClick(this.back, () => {
      this.go(this.step === "results" ? "date" : "drive");
    });
    onClick(this.next, () => this.goOn());
    onClick(this.stop, events.onStop);
    this.go("drive");
  }

  /** `snapshots` is `null` when Windows did not give the list. */
  setSnapshots(drives: readonly Drive[], snapshots: readonly Snapshot[] | null): void {
    this.snapshots = [...(snapshots ?? [])].sort((one, other) => one.created - other.created);
    const hasSnapshots = (drive: Drive): boolean => this.of(drive.letter).length > 0;
    if (!drives.some((drive) => drive.letter === this.letter && hasSnapshots(drive))) {
      this.letter = drives.find(hasSnapshots)?.letter ?? null;
    }
    const cards = drives.map((drive) => this.driveCard(drive));
    byId("wizard-drives", HTMLElement).replaceChildren(...cards);
    byId("wizard-empty", HTMLElement).hidden = this.snapshots.length > 0;
    byId("wizard-empty-help", HTMLElement).hidden = snapshots === null;
    setText(
      "wizard-empty-title",
      snapshots === null
        ? "Couldn’t list snapshots. Run Recovery as administrator, then try again."
        : "No snapshots",
    );
    if (this.step === "date") this.go("drive");
    else this.refresh();
  }

  /** Another task uses the drives. */
  setBusy(isBusy: boolean): void {
    this.isBusy = isBusy;
    this.refresh();
  }

  private of(letter: string | null): Snapshot[] {
    return this.snapshots.filter((snapshot) => snapshot.letter === letter);
  }

  private async goOn(): Promise<void> {
    if (this.step === "drive") {
      this.showTimeline();
      this.go("date");
    } else if (this.step === "results") {
      if (this.filesFound === 0) this.go("date");
      else this.events.onShowFiles();
    } else if (this.chosen !== null) {
      await this.compare(this.chosen);
    }
  }

  private go(step: Step): void {
    this.step = step;
    for (const name of STEPS) {
      byId(`wizard-${name}`, HTMLElement).hidden = name !== step;
      const mark = byId(`step-${name}`, HTMLLIElement);
      mark.ariaCurrent = name === step ? "step" : null;
      mark.classList.toggle("done", STEPS.indexOf(name) < STEPS.indexOf(step));
    }
    const isEmpty = step === "results" && this.filesFound === 0;
    this.next.textContent = isEmpty ? "Choose Another Date" : NEXT_LABELS[step];
    this.refresh();
  }

  private refresh(): void {
    this.page.classList.toggle("comparing", this.isComparing);
    this.back.hidden = this.step === "drive" || this.isComparing;
    this.stop.hidden = !this.isComparing;
    this.next.hidden = this.isComparing;
    this.next.disabled =
      (this.step === "drive" && this.letter === null) ||
      (this.step === "date" && (this.chosen === null || this.isBusy));
  }

  private driveCard(drive: Drive): HTMLLabelElement {
    const snapshots = this.of(drive.letter);
    const input = create("input");
    input.type = "radio";
    input.name = "wizard-drive";
    input.disabled = snapshots.length === 0;
    input.checked = drive.letter === this.letter;
    input.addEventListener("change", () => {
      this.letter = drive.letter;
      this.refresh();
    });
    const [oldest] = snapshots;
    const details =
      oldest === undefined
        ? "No snapshots"
        : `${count(snapshots.length, "snapshot")}, back to ${formatDay(oldest.created)}`;
    const text = create("span", "", create("strong", "", driveName(drive)), details);
    return create("label", "drive-card", input, icon("drive"), text);
  }

  private showTimeline(): void {
    const snapshots = this.of(this.letter);
    const times = snapshots.map(({ created }) => created);
    const points = placePoints(times, Date.now());
    const dots = snapshots.map((snapshot, index) => {
      const { position, isLabelled } = points[index] ?? { position: 0, isLabelled: false };
      const input = create("input");
      input.type = "radio";
      input.name = "wizard-snapshot";
      input.ariaLabel = formatDate(snapshot.created);
      input.addEventListener("change", () => {
        this.choose(snapshot, position);
      });
      const date = create("span", "point-date", isLabelled ? formatDay(snapshot.created) : "");
      const dot = create("label", "point", input, create("span", "dot"), date);
      dot.title = formatDate(snapshot.created);
      dot.style.left = `${String(position)}%`;
      return { input, dot, snapshot, position };
    });
    byId("timeline-points", HTMLElement).replaceChildren(...dots.map(({ dot }) => dot));
    // The newest is the most likely to be whole.
    const known = dots.find(({ snapshot }) => snapshot.number === this.chosen?.number);
    const first = known ?? dots.at(-1);
    this.chosen = null;
    if (first === undefined) return;
    first.input.checked = true;
    this.choose(first.snapshot, first.position);
  }

  private choose(snapshot: Snapshot, position: number): void {
    this.chosen = snapshot;
    byId("timeline-range", HTMLElement).style.left = `${String(position)}%`;
    setText("wizard-date-chosen", formatDate(snapshot.created));
    setText("wizard-date-age", formatAge(snapshot.created, Date.now()));
    this.refresh();
  }

  private async compare(snapshot: Snapshot): Promise<void> {
    this.isComparing = true;
    this.filesFound = 0;
    this.progress.removeAttribute("value");
    setText("wizard-status", "Comparing then and now");
    setText("wizard-status-details", "Reading the file lists");
    byId("wizard-figures", HTMLElement).hidden = true;
    this.go("results");
    const result = await this.events.onCompare(snapshot, (update) => {
      this.update(update);
    });
    this.isComparing = false;
    if (result === null) {
      this.go("date");
      return;
    }
    this.showResult(snapshot, result);
  }

  private update({ stage, done, total, stats }: ScanUpdate): void {
    if (total > 0) {
      this.progress.max = total;
      this.progress.value = done;
    }
    const found = sum(stats.map(extensionTotal)).files;
    const status =
      stage === "index" ? "Reading the file lists" : `${count(found, "missing file")} found`;
    setText("wizard-status-details", status);
  }

  private showResult({ created }: Snapshot, { files, stats }: ScanResult): void {
    this.filesFound = files.length;
    const date = formatDate(created);
    const isEmpty = files.length === 0;
    setText("wizard-status", isEmpty ? "No missing file found" : count(files.length, "file"));
    setText(
      "wizard-status-details",
      isEmpty
        ? `Compared with ${date} by name, size and date. If the files were deleted before then, choose an earlier date.`
        : `On the drive on ${date}, gone today.`,
    );
    const total = (kind: string): string =>
      formatNumber(sum(stats.filter((row) => row.kind === kind).map(extensionTotal)).files);
    setText("wizard-photos", total("image"));
    setText("wizard-videos", total("video"));
    setText("wizard-size", formatSize(sum(stats.map(extensionTotal)).size));
    byId("wizard-figures", HTMLElement).hidden = isEmpty;
    this.go("results");
  }
}
