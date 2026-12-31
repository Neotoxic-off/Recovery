import type { Drive, Snapshot } from "./backend";
import { type Card, cards } from "./cards";
import { byId } from "./dom";
import { count, driveName, formatDay, formatSize } from "./text";

export type Source =
  | { readonly type: "drive"; readonly drive: Drive }
  | { readonly type: "snapshots" | "image" | "case" | "lastCase" };

/** First step: where the files were. */
export class SourcePage {
  chosen: Source | null = null;
  private drives: readonly Drive[] = [];
  /** `null` when Windows does not tell. */
  private snapshots: readonly Snapshot[] | null = [];
  private hasLastCase = false;

  constructor(private readonly onChange: () => void) {}

  setDrives(drives: readonly Drive[]): void {
    this.drives = drives;
    const { chosen } = this;
    if (chosen === null || chosen.type === "drive") {
      const same = drives.find(({ letter }) => letter === chosen?.drive.letter);
      const drive = same ?? drives[0];
      this.chosen = drive === undefined ? null : { type: "drive", drive };
    }
    byId("no-drive", HTMLElement).hidden = drives.length > 0;
    this.render();
  }

  setSnapshots(snapshots: readonly Snapshot[] | null): void {
    this.snapshots = snapshots;
    this.render();
  }

  showLastCase(exists: boolean): void {
    this.hasLastCase = exists;
    byId("forget-case", HTMLButtonElement).hidden = !exists;
    if (!exists && this.chosen?.type === "lastCase") this.chosen = null;
    this.render();
  }

  private render(): void {
    const drives = this.drives.map((drive): Card<Source> => {
      const space = `${formatSize(drive.free)} free of ${formatSize(drive.size)}`;
      return {
        value: { type: "drive", drive },
        icon: "drive",
        title: driveName(drive),
        details: `${drive.filesystem}, ${space}`,
      };
    });
    byId("drives", HTMLElement).replaceChildren(...this.cards(drives));
    byId("other-sources", HTMLElement).replaceChildren(...this.cards(this.others()));
  }

  private others(): Card<Source>[] {
    const others: Card<Source>[] = [
      {
        value: { type: "snapshots" },
        icon: "snapshot",
        title: "Earlier Date of a Drive",
        details: describeSnapshots(this.snapshots),
        isDisabled: this.snapshots === null || this.snapshots.length === 0,
      },
      {
        value: { type: "image" },
        icon: "image",
        title: "Disk Image",
        details: "A copy of a drive, or a Windows thumbnail cache",
      },
      {
        value: { type: "case" },
        icon: "case",
        title: "Saved Scan",
        details: "Go on with a scan you saved",
      },
    ];
    if (!this.hasLastCase) return others;
    const details = "Saved automatically on this computer";
    return [
      { value: { type: "lastCase" }, icon: "refresh", title: "Last Deep Scan", details },
      ...others,
    ];
  }

  private cards(choices: readonly Card<Source>[]): HTMLLabelElement[] {
    return cards(
      "source",
      choices,
      (source) => isSame(source, this.chosen),
      (source) => {
        this.chosen = source;
        this.onChange();
      },
    );
  }
}

function isSame(one: Source, other: Source | null): boolean {
  if (one.type !== "drive" || other?.type !== "drive") return one.type === other?.type;
  return one.drive.letter === other.drive.letter;
}

export function describeSnapshots(snapshots: readonly Snapshot[] | null): string {
  if (snapshots === null) return "Couldn’t list Windows snapshots: run Recovery as administrator";
  if (snapshots.length === 0) return "No snapshots: System Protection is off in Windows";
  const oldest = Math.min(...snapshots.map(({ created }) => created));
  return `${count(snapshots.length, "Windows snapshot")}, back to ${formatDay(oldest)}`;
}
