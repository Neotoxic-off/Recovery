import type { Depth, Drive, Snapshot } from "./backend";
import { type Card, cards } from "./cards";
import { byId, create, setText } from "./dom";
import { driveName, formatAge, formatDate, formatSize } from "./text";

export type Method =
  | { readonly type: "scan"; readonly depth: Depth }
  | { readonly type: "image" }
  | { readonly type: "snapshot"; readonly snapshot: Snapshot };

const DRIVE_METHODS: readonly Card<Method>[] = [
  {
    value: { type: "scan", depth: "quick" },
    icon: "files",
    title: "Quick Scan",
    details: "For recently deleted files. Minutes at most.",
  },
  {
    value: { type: "scan", depth: "deep" },
    icon: "overview",
    title: "Deep Scan",
    details: "For a formatted card, or when Quick Scan finds nothing. Can take hours.",
  },
  {
    value: { type: "image" },
    icon: "image",
    title: "Copy the Drive First",
    details: "For a failing drive, or as evidence. Saves an image to another drive, then scans it.",
  },
];

const NEXT_LABELS: Readonly<Record<Method["type"], string>> = {
  scan: "Start Scan",
  image: "Choose Folder…",
  snapshot: "Find Deleted Files",
};

/** Second step: how to look for the files, or in which earlier state of a drive. */
export class MethodPage {
  chosen: Method | null = null;

  constructor(private readonly onChange: () => void) {}

  get nextLabel(): string {
    return NEXT_LABELS[this.chosen?.type ?? "scan"];
  }

  showDrive(drive: Drive): void {
    setText("method-title", "How should Recovery look for them?");
    setText("method-help", `${driveName(drive)}, ${describeDrive(drive)}`);
    this.showCards(DRIVE_METHODS);
    this.showAdvice(advise(drive));
  }

  showSnapshots(snapshots: readonly Snapshot[]): void {
    setText("method-title", "When were the files still there?");
    setText("method-help", "Choose a date before you deleted them. An older date finds more.");
    const newestFirst = snapshots.toSorted((one, other) => other.created - one.created);
    this.showCards(
      newestFirst.map((snapshot) => ({
        value: { type: "snapshot", snapshot },
        icon: "snapshot",
        title: formatDate(snapshot.created),
        details: `${formatAge(snapshot.created, Date.now())}, drive ${snapshot.letter}:`,
      })),
    );
    this.showAdvice([]);
  }

  showDiagnosis(erasedPercent: number): void {
    byId("advice", HTMLUListElement).append(create("li", "", describeDiagnosis(erasedPercent)));
  }

  private showCards(choices: readonly Card<Method>[]): void {
    this.chosen = choices[0]?.value ?? null;
    const list = byId("methods", HTMLElement);
    list.replaceChildren(
      ...cards(
        "method",
        choices,
        (method) => method === this.chosen,
        (method) => {
          this.chosen = method;
          this.onChange();
        },
      ),
    );
  }

  private showAdvice(advice: readonly string[]): void {
    const list = byId("advice", HTMLUListElement);
    list.replaceChildren(...advice.map((text) => create("li", "", text)));
  }
}

/** `NTFS, 999 GB, SSD` */
export function describeDrive({ filesystem, size, isSsd }: Drive): string {
  return `${filesystem}, ${formatSize(size)}${isSsd ? ", SSD" : ""}`;
}

/** What to know before a scan, most important first. */
export function advise({ filesystem, isSsd, isSystem }: Drive): string[] {
  const advice = [
    "Stop using this drive until your files are recovered, and save them to another drive.",
  ];
  if (filesystem === "NTFS") advice.push("Deleted recently? Look in the Recycle Bin first.");
  if (isSsd) {
    advice.push("Windows usually erases deleted files on an SSD soon, so expect fewer results.");
  }
  advice.push("Clicking, slow or disconnecting? Don’t scan it: copy the drive first.");
  if (isSystem) {
    advice.push(
      "This drive holds Windows, so its scans are not saved automatically: use Save Scan.",
    );
  }
  return advice;
}

export function describeDiagnosis(erasedPercent: number): string {
  const share = `${String(erasedPercent)}% of free space is already erased, judging by samples.`;
  if (erasedPercent >= 95) return `${share} A deep scan is unlikely to find much.`;
  if (erasedPercent >= 50) return `${share} A deep scan can only find files in the rest.`;
  return `${String(100 - erasedPercent)}% of free space still holds data, judging by samples. A deep scan has something to search.`;
}
