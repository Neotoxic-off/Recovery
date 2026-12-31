import type { FoundFile } from "./backend";
import { byId, create, onClick } from "./dom";
import { createMedia, releaseMedia } from "./media";
import {
  describeCondition,
  explainCondition,
  formatPlace,
  ORIGIN_NAMES,
  formatDate,
  formatNumber,
  formatSize,
} from "./text";

const SECTOR_LENGTH = 512;

export type Fact = readonly [label: string, value: string];

export interface Facts {
  readonly main: readonly Fact[];
  /** For investigators, folded away. */
  readonly technical: readonly Fact[];
}

/** Side panel with the preview, facts and actions of one file. */
export class Inspector {
  private readonly dialog = byId("quick-look", HTMLDialogElement);
  private readonly stage = byId("quick-look-stage", HTMLDivElement);

  /** Stays as the user left it from one file to the next. */
  private isTechnicalOpen = false;

  constructor(
    private readonly panel: HTMLElement,
    private readonly hint: string,
  ) {
    this.clear();
  }

  clear(): void {
    this.release();
    this.panel.replaceChildren(create("p", "hint", this.hint));
  }

  show(file: FoundFile, url: string, facts: Facts, ...actions: HTMLElement[]): void {
    this.release();
    const preview = create("button", "inspector-preview", createMedia(file, url, false));
    preview.type = "button";
    preview.ariaLabel = `Quick Look at ${file.name}`;
    onClick(preview, () => {
      this.quickLook(file, url);
    });
    this.panel.replaceChildren(
      preview,
      create("h2", "", file.name),
      factList([...describe(file), ...facts.main]),
      this.technical([...describePlace(file), ...facts.technical]),
      ...actions,
    );
  }

  private technical(facts: readonly Fact[]): HTMLDetailsElement {
    const details = create("details", "", create("summary", "", "Technical Details"));
    details.append(factList(facts));
    details.open = this.isTechnicalOpen;
    details.addEventListener("toggle", () => {
      this.isTechnicalOpen = details.open;
    });
    return details;
  }

  private quickLook(file: FoundFile, url: string): void {
    this.dialog.ariaLabel = file.name;
    this.stage.replaceChildren(createMedia(file, url, true));
    this.dialog.addEventListener(
      "close",
      () => {
        releaseMedia(this.stage);
      },
      { once: true },
    );
    this.dialog.showModal();
  }

  private release(): void {
    const preview = this.panel.querySelector<HTMLElement>(".inspector-preview");
    if (preview !== null) releaseMedia(preview);
  }
}

function factList(facts: readonly Fact[]): HTMLDListElement {
  const list = create("dl", "facts");
  for (const [label, value] of facts) {
    list.append(create("div", "", create("dt", "", label), create("dd", "", value)));
  }
  return list;
}

function describe(file: FoundFile): Fact[] {
  const isNamed = file.origin === "filesystem" || file.origin === "snapshot";
  return [
    ["Size", `${formatSize(file.size)} (${formatNumber(file.size)} bytes)`],
    ["Condition", describeCondition(file)],
    ["Reason", explainCondition(file)],
    ["Modified", file.modified === null ? "Unknown" : formatDate(file.modified)],
    ["Taken", file.metadata.taken ?? "Unknown"],
    ["Camera", file.metadata.camera ?? "Unknown"],
    ["Place", formatPlace(file.metadata.place)],
    ["Original folder", isNamed ? `\\${file.folder}` : "Unknown"],
  ];
}

function describePlace(file: FoundFile): Fact[] {
  const sector = file.position === null ? null : Math.floor(file.position / SECTOR_LENGTH);
  return [
    ["Found by", ORIGIN_NAMES[file.origin]],
    ["First sector", sector === null ? "Inside the file index" : formatNumber(sector)],
    ["Fragments", formatNumber(file.fragments)],
  ];
}
