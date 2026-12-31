import { type FoundFile, foundUrl, type Gap, type Kind, type ScanResult } from "./backend";
import { byId, choice, create, onClick, setText } from "./dom";
import { FileTable } from "./file-table";
import {
  type Column,
  COLUMNS,
  CONDITION_FILTERS,
  type Filters,
  KIND_FILTERS,
  type Sort,
  visibleFiles,
} from "./filters";
import { type Facts, Inspector } from "./inspector";
import { sum } from "./stats";
import { count, describeGap, extensionOf, formatSize } from "./text";

const REBUILDABLE: ReadonlySet<string> = new Set(["mp4", "mov", "m4v", "qt", "3gp", "insv"]);

export interface FilesPageEvents {
  readonly onRecover: (files: readonly FoundFile[]) => Promise<void>;
  readonly onRepair: (file: FoundFile) => Promise<void>;
  readonly onVerify: (files: readonly FoundFile[]) => Promise<void>;
}

const NO_FACTS: Facts = { main: [], technical: [] };

/** Everything a finished scan found, to sort, inspect and choose from. */
export class FilesPage {
  private readonly form = byId("filters", HTMLFormElement);
  private readonly search = byId("search", HTMLInputElement);
  private readonly extensions = byId("extension", HTMLSelectElement);
  private readonly selectAll = byId("select-all", HTMLButtonElement);
  private readonly recover = byId("recover", HTMLButtonElement);
  private readonly repair = actionButton("Repair Video…", async () => {
    if (this.current !== null) await this.events.onRepair(this.current);
  });
  private readonly verify = byId("verify", HTMLButtonElement);
  private readonly inspector = new Inspector(
    byId("file-inspector", HTMLElement),
    "Select a file to see its preview and evidence.",
  );
  private readonly table: FileTable;
  private readonly selected = new Set<number>();
  private scan = 0;
  /** Name of the drive or image the files come from. */
  private source = "";
  private files: readonly FoundFile[] = [];
  private visible: FoundFile[] = [];
  private sort: Sort = { column: "size", descending: true };
  /** The file in the inspector. */
  private current: FoundFile | null = null;
  private isBusy = false;

  constructor(private readonly events: FilesPageEvents) {
    this.repair.title =
      "Rebuilds this video with a healthy one from the same camera. Picture only, no sound.";
    this.table = new FileTable(byId("file-grid", HTMLElement), {
      onFocus: (file): void => {
        this.current = file;
        const actions = isRebuildable(file) ? [this.repair] : [];
        this.inspector.show(file, foundUrl(this.scan, file), NO_FACTS, ...actions);
      },
      onSelect: (files, isSelected): void => {
        this.select(files, isSelected);
      },
    });
    this.form.addEventListener("input", () => {
      this.refresh();
    });
    this.form.addEventListener("submit", (event) => {
      event.preventDefault();
    });
    for (const column of COLUMNS) {
      onClick(byId(`sort-${column}`, HTMLButtonElement), () => {
        this.sortBy(column);
      });
    }
    onClick(this.selectAll, () => {
      this.select(this.visible, !this.areAllSelected());
    });
    onClick(this.recover, () => events.onRecover(this.chosen()));
    onClick(this.verify, () => events.onVerify(this.toVerify()));
    document.addEventListener("keydown", (event) => {
      this.onKey(event);
    });
    this.refresh();
  }

  clear(): void {
    this.source = "";
    this.list({ scan: 0, files: [], gaps: [] });
  }

  /** Same files, with more known about them: filters and selection stay. */
  update({ files }: Pick<ScanResult, "files">): void {
    this.files = files;
    this.refresh();
  }

  show(result: ScanResult): void {
    this.source = result.subject.name;
    this.list(result);
  }

  private list({ scan, files, gaps }: Pick<ScanResult, "scan" | "files" | "gaps">): void {
    this.scan = scan;
    this.files = files;
    this.selected.clear();
    this.showGaps(gaps);
    const names = new Set(files.map((file) => extensionOf(file.name)));
    const options = [...names].sort().map((name) => new Option(name.toUpperCase(), name));
    this.extensions.replaceChildren(new Option("All Extensions", ""), ...options);
    this.form.reset();
    this.refresh();
  }

  /** Narrows the list to a part of the overview chart. */
  explore(kind: Kind, extension: string): void {
    this.form.reset();
    byId(`kind-${kind}`, HTMLInputElement).checked = true;
    this.extensions.value = extension;
    this.refresh();
  }

  setBusy(isBusy: boolean): void {
    this.isBusy = isBusy;
    this.showSelection();
  }

  private readFilters(): Filters {
    return {
      kind: choice(this.form, "kind", KIND_FILTERS),
      condition: choice(this.form, "condition", CONDITION_FILTERS),
      extension: this.extensions.value,
      search: this.search.value,
    };
  }

  private refresh(): void {
    this.visible = visibleFiles(this.files, this.readFilters(), this.sort);
    this.inspector.clear();
    this.table.show(this.visible, this.selected);
    for (const column of COLUMNS) {
      const header = byId(`sort-${column}`, HTMLButtonElement).parentElement;
      const direction = this.sort.descending ? "descending" : "ascending";
      if (header !== null) header.ariaSort = column === this.sort.column ? direction : "none";
    }
    byId("files-empty", HTMLElement).hidden = this.visible.length > 0;
    setText("files-empty", this.explainEmpty());
    this.showSelection();
  }

  private explainEmpty(): string {
    if (this.source === "") return "Scan a drive to list its deleted files.";
    if (this.files.length === 0) return "This scan found no deleted photos or videos.";
    return this.files.every((file) => file.condition === "lost")
      ? "Only names were found: the content of these files is gone. Choose Any Condition to see them."
      : "No files match these filters.";
  }

  private sortBy(column: Column): void {
    const isSame = this.sort.column === column;
    this.sort = { column, descending: isSame && !this.sort.descending };
    this.refresh();
  }

  private select(files: readonly FoundFile[], isSelected: boolean): void {
    for (const { id, condition } of files) {
      if (isSelected && condition !== "lost") this.selected.add(id);
      else this.selected.delete(id);
    }
    this.table.render();
    this.showSelection();
  }

  private chosen(): FoundFile[] {
    return this.files.filter((file) => this.selected.has(file.id));
  }

  private showGaps(gaps: readonly Gap[]): void {
    byId("gaps", HTMLDetailsElement).hidden = gaps.length === 0;
    const missing = gaps.reduce((total, gap) => total + gap.count, 0);
    setText("gaps-summary", `${count(missing, "number")} missing from the file names`);
    byId("gaps-list", HTMLUListElement).replaceChildren(
      ...gaps.map((gap) => create("li", "", describeGap(gap))),
    );
  }

  /** The selection, or everything shown without one. */
  private toVerify(): FoundFile[] {
    const files = this.selected.size > 0 ? this.chosen() : this.visible;
    return files.filter((file) => file.condition !== "lost" && file.verdict === null);
  }

  private areAllSelected(): boolean {
    const recoverable = this.visible.filter((file) => file.condition !== "lost");
    return recoverable.length > 0 && recoverable.every((file) => this.selected.has(file.id));
  }

  private showSelection(): void {
    const chosen = this.chosen();
    const shown = count(this.visible.length, "file");
    const from = this.source === "" ? "" : ` from ${this.source}`;
    const size = formatSize(sum(chosen.map((file) => ({ files: 1, size: file.size }))).size);
    setText(
      "files-summary",
      chosen.length === 0
        ? `${shown}${from}`
        : `${String(chosen.length)} of ${shown}${from} selected, ${size}`,
    );
    this.selectAll.textContent = this.areAllSelected() ? "Deselect All" : "Select All";
    this.selectAll.disabled = this.visible.length === 0;
    this.recover.disabled = this.isBusy || chosen.length === 0;
    this.recover.title = chosen.length === 0 ? "Select the files to recover first." : "";
    this.repair.disabled = this.isBusy;
    this.verify.disabled = this.isBusy || this.toVerify().length === 0;
  }

  private onKey(event: KeyboardEvent): void {
    const isHidden = this.form.offsetParent === null;
    if (!event.ctrlKey || isHidden || document.querySelector("dialog[open]") !== null) return;
    if (event.key === "f") this.search.focus();
    else if (event.key === "a" && event.target !== this.search) this.select(this.visible, true);
    else return;
    event.preventDefault();
  }
}

/** A recording cut before its end, in a format that can be rebuilt. */
function isRebuildable(file: FoundFile): boolean {
  const isCut = file.condition === "partial" && file.flaw !== "doubtful";
  return isCut && REBUILDABLE.has(extensionOf(file.name));
}

export function actionButton(label: string, action: () => Promise<void>): HTMLButtonElement {
  const button = create("button", "", label);
  button.type = "button";
  onClick(button, action);
  return button;
}
