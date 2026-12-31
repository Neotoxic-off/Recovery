import type { Drive } from "./backend";
import { byId, create, icon, onClick } from "./dom";
import { driveName, formatSize } from "./text";

export const PAGES = ["overview", "files", "recovered", "snapshots"] as const;
export type Page = (typeof PAGES)[number];

export interface SidebarEvents {
  readonly onDrive: (drive: Drive) => void;
  readonly onImage: () => Promise<void>;
  readonly onOpenCase: () => Promise<void>;
  readonly onLastCase: () => Promise<void>;
  readonly onForget: () => Promise<void>;
  readonly onRefresh: () => Promise<void>;
}

/** Chooses the page on screen and the drive to work on. */
export class Sidebar {
  private readonly drives = byId("drives", HTMLUListElement);
  private readonly openImage = byId("open-image", HTMLButtonElement);
  private readonly openCase = byId("open-case", HTMLButtonElement);
  private readonly lastCase = byId("last-case", HTMLButtonElement);
  private readonly forget = byId("forget-case", HTMLButtonElement);
  private readonly refresh = byId("refresh", HTMLButtonElement);

  constructor(private readonly events: SidebarEvents) {
    onClick(this.openImage, events.onImage);
    onClick(this.openCase, events.onOpenCase);
    onClick(this.lastCase, events.onLastCase);
    onClick(this.forget, events.onForget);
    onClick(this.refresh, events.onRefresh);
    for (const page of PAGES) {
      onClick(byId(`nav-${page}`, HTMLButtonElement), () => {
        this.show(page);
      });
    }
    this.show("overview");
  }

  show(page: Page): void {
    for (const name of PAGES) {
      byId(`page-${name}`, HTMLElement).hidden = name !== page;
      byId(`nav-${name}`, HTMLButtonElement).ariaCurrent = name === page ? "page" : null;
    }
  }

  setDrives(drives: readonly Drive[]): void {
    this.drives.replaceChildren(...drives.map((drive) => this.row(drive)));
  }

  showLastCase(exists: boolean): void {
    byId("last-case-row", HTMLElement).hidden = !exists;
  }

  /** `letter` is empty when working on a disk image. */
  markDrive(letter: string): void {
    for (const button of this.drives.querySelectorAll("button")) {
      button.ariaCurrent = button.dataset["letter"] === letter ? "true" : null;
    }
  }

  setBusy(isBusy: boolean): void {
    for (const button of [
      this.openImage,
      this.openCase,
      this.lastCase,
      this.forget,
      this.refresh,
    ]) {
      button.disabled = isBusy;
    }
    for (const button of this.drives.querySelectorAll("button")) button.disabled = isBusy;
  }

  private row(drive: Drive): HTMLLIElement {
    const space = `${formatSize(drive.free)} free of ${formatSize(drive.size)}`;
    const text = create("span", "row-text", driveName(drive), create("small", "", space));
    const button = create("button", "row", icon("drive"), text);
    button.type = "button";
    button.dataset["letter"] = drive.letter;
    onClick(button, () => {
      this.events.onDrive(drive);
    });
    return create("li", "", button);
  }
}
