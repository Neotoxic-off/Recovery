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

/** Side panel with the preview, facts and actions of one file. */
export class Inspector {
  private readonly dialog = byId("quick-look", HTMLDialogElement);
  private readonly stage = byId("quick-look-stage", HTMLDivElement);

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

  show(file: FoundFile, url: string, facts: readonly Fact[], ...actions: HTMLElement[]): void {
    this.release();
    const preview = create("button", "inspector-preview", createMedia(file, url, false));
    preview.type = "button";
    preview.ariaLabel = `Quick Look at ${file.name}`;
    onClick(preview, () => {
      this.quickLook(file, url);
    });
    const list = create("dl", "facts");
    for (const [label, value] of [...describe(file), ...facts]) {
      list.append(create("div", "", create("dt", "", label), create("dd", "", value)));
    }
    this.panel.replaceChildren(preview, create("h2", "", file.name), list, ...actions);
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

function describe(file: FoundFile): Fact[] {
  const isNamed = file.origin === "filesystem" || file.origin === "snapshot";
  const sector = file.position === null ? null : Math.floor(file.position / SECTOR_LENGTH);
  return [
    ["Size", `${formatSize(file.size)} (${formatNumber(file.size)} bytes)`],
    ["Condition", describeCondition(file)],
    ["Reason", explainCondition(file)],
    ["Modified", file.modified === null ? "Unknown" : formatDate(file.modified)],
    ["Taken", file.metadata.taken ?? "Unknown"],
    ["Camera", file.metadata.camera ?? "Unknown"],
    ["Place", formatPlace(file.metadata.place)],
    ["Original folder", isNamed ? `\\${file.folder}` : "Unknown"],
    ["Found by", ORIGIN_NAMES[file.origin]],
    ["First sector", sector === null ? "Inside the file index" : formatNumber(sector)],
    ["Fragments", formatNumber(file.fragments)],
  ];
}
