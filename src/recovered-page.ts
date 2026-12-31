import { type EvidenceCheck, type RecoveredFile, recoveredUrl, reveal } from "./backend";
import { byId, create, onClick, setText } from "./dom";
import { actionButton } from "./files-page";
import { type Facts, Inspector } from "./inspector";
import { createMedia, releaseMedia } from "./media";
import { COPY_NAMES, type Recovery } from "./report";
import { sum } from "./stats";
import { count, formatDate, formatNumber, formatSize } from "./text";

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

  constructor(onCheck: () => Promise<void>) {
    onClick(byId("check-evidence", HTMLButtonElement), onCheck);
  }

  showCheck(check: EvidenceCheck): void {
    const { state, title, details } = describeCheck(check);
    const box = byId("evidence-check", HTMLElement);
    box.hidden = false;
    box.dataset["state"] = state;
    box.replaceChildren(
      create("strong", "", title),
      ...details.map((detail) => create("span", "", detail)),
    );
  }

  add(recovery: Recovery, reportPath: string | null): void {
    const tally = { files: recovery.files.length, size: totalSize(recovery.files) };
    this.total = sum([this.total, tally]);
    setText(
      "recovered-summary",
      `${count(this.total.files, "file")}, ${formatSize(this.total.size)}`,
    );
    byId("recovered-empty", HTMLElement).hidden = true;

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

export interface Verdict {
  /** `unknown`: nothing changed, but anyone may have signed it. */
  readonly state: "passed" | "unknown" | "failed";
  readonly title: string;
  readonly details: readonly string[];
}

export function describeCheck(check: EvidenceCheck): Verdict {
  const { signer, publicKey, intact, changed, missing } = check;
  const details: string[] = [];
  if (changed.length > 0) details.push(`Changed: ${changed.join(", ")}`);
  if (missing.length > 0) details.push(`Missing: ${missing.join(", ")}`);
  if (publicKey !== "") details.push(`Public key: ${publicKey}`);
  if (signer === "nobody") {
    const title = "Failed: the record was changed, or never signed. Don’t trust what it says.";
    return { state: "failed", title, details };
  }
  if (changed.length + missing.length > 0) {
    const problems = `${count(changed.length, "file")} changed, ${formatNumber(missing.length)} missing`;
    return { state: "failed", title: `Failed: ${problems}. The record itself is intact.`, details };
  }
  if (signer === "anotherComputer") {
    const title = `${count(intact, "file")} match the record, but its signer is unknown. Compare the key below with the one you were given.`;
    return { state: "unknown", title, details };
  }
  const title = `Passed: ${count(intact, "file")} match the record signed on this computer.`;
  return { state: "passed", title, details };
}
