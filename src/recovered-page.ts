import { type RecoveredFile, recoveredUrl, reveal } from "./backend";
import { byId, create, setText } from "./dom";
import { actionButton } from "./files-page";
import { type Facts, Inspector } from "./inspector";
import { createMedia, releaseMedia } from "./media";
import { COPY_NAMES, type Recovery } from "./report";
import { sum } from "./stats";
import { count, formatDate, formatSize } from "./text";

/** The recovered files themselves, read from their copies, with their evidence. */
export class RecoveredPage {
  private readonly list = byId("recoveries", HTMLElement);
  private readonly inspector = new Inspector(
    byId("recovered-inspector", HTMLElement),
    "Select a file to see its digest and origin.",
  );
  private readonly files = new Map<Element, RecoveredFile>();
  private readonly visibility = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) this.toggleMedia(entry);
    },
    { root: this.list, rootMargin: "300px" },
  );
  private total = { files: 0, size: 0 };

  get count(): number {
    return this.total.files;
  }

  add(recovery: Recovery, reportPath: string | null): void {
    const tally = { files: recovery.files.length, size: totalSize(recovery.files) };
    this.total = sum([this.total, tally]);
    setText(
      "recovered-summary",
      `${count(this.total.files, "file")}, ${formatSize(this.total.size)}`,
    );

    const facts = `${formatDate(recovery.date.getTime())}. ${count(tally.files, "file")}, ${formatSize(tally.size)}, saved to ${recovery.destination}`;
    const title = create("div", "", create("h2", "", recovery.source), create("p", "", facts));
    const actions = [actionButton("Show in Explorer", () => reveal(recovery.destination))];
    if (reportPath !== null) actions.push(actionButton("Show Report", () => reveal(reportPath)));
    const tiles = create("ul", "tiles", ...recovery.files.map((file) => this.tile(file)));
    this.list.prepend(
      create("section", "recovery", create("header", "", title, ...actions), tiles),
    );
  }

  private tile(file: RecoveredFile): HTMLLIElement {
    const media = create("span", "tile-media");
    const button = create("button", "tile", media, create("span", "tile-name", file.name));
    button.type = "button";
    button.addEventListener("click", () => {
      this.list.querySelector(".tile[aria-current]")?.removeAttribute("aria-current");
      button.ariaCurrent = "true";
      this.inspect(file);
    });
    this.files.set(media, file);
    this.visibility.observe(media);
    return create("li", "", button);
  }

  private inspect(file: RecoveredFile): void {
    const facts: Facts = {
      main: [
        ["Copy", COPY_NAMES[file.copy]],
        ["Saved to", file.path],
      ],
      technical: [
        ["SHA-256", file.sha256],
        ["Unreadable", formatSize(file.unreadableBytes)],
      ],
    };
    const show = actionButton("Show in Explorer", () => reveal(file.path));
    this.inspector.show(file, recoveredUrl(file), facts, show);
  }

  private toggleMedia({ target, isIntersecting }: IntersectionObserverEntry): void {
    const file = this.files.get(target);
    if (file === undefined || !(target instanceof HTMLElement)) return;
    if (!isIntersecting) releaseMedia(target);
    else if (!target.hasChildNodes()) target.append(createMedia(file, recoveredUrl(file), false));
  }
}

function totalSize(files: readonly RecoveredFile[]): number {
  return files.reduce((total, file) => total + file.size, 0);
}
