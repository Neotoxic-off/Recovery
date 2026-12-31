import type { FoundFile } from "./backend";
import { create } from "./dom";
import { describeCondition, extensionOf, formatDate, formatSize } from "./text";

const ROW_HEIGHT = 30;
const EXTRA_ROWS = 8;

export interface FileTableEvents {
  readonly onFocus: (file: FoundFile) => void;
  readonly onSelect: (files: readonly FoundFile[], selected: boolean) => void;
}

/** A list of any length: only the rows on screen exist. */
export class FileTable {
  private readonly body = create("div", "table-body");
  private files: readonly FoundFile[] = [];
  private selected: ReadonlySet<number> = new Set();
  private current = -1;

  constructor(
    private readonly scroller: HTMLElement,
    private readonly events: FileTableEvents,
  ) {
    scroller.append(this.body);
    scroller.addEventListener("scroll", () => {
      this.render();
    });
    scroller.addEventListener("keydown", (event) => {
      this.onKey(event);
    });
    new ResizeObserver(() => {
      this.render();
    }).observe(scroller);
  }

  show(files: readonly FoundFile[], selected: ReadonlySet<number>): void {
    this.files = files;
    this.selected = selected;
    this.current = -1;
    this.scroller.scrollTop = 0;
    this.scroller.ariaRowCount = String(files.length);
    this.body.style.height = `${String(files.length * ROW_HEIGHT)}px`;
    this.render();
  }

  render(): void {
    const first = Math.max(0, Math.floor(this.scroller.scrollTop / ROW_HEIGHT) - EXTRA_ROWS);
    const length = Math.ceil(this.scroller.clientHeight / ROW_HEIGHT) + 2 * EXTRA_ROWS;
    const rows = this.files.slice(first, first + length);
    this.body.replaceChildren(...rows.map((file, index) => this.row(file, first + index)));
  }

  private row(file: FoundFile, position: number): HTMLElement {
    const isSelected = this.selected.has(file.id);
    const checkbox = create("input");
    checkbox.type = "checkbox";
    checkbox.tabIndex = -1;
    checkbox.checked = isSelected;
    checkbox.disabled = file.condition === "lost";
    checkbox.ariaLabel = `Select ${file.name}`;
    const row = create(
      "div",
      `table-row ${file.condition}`,
      checkbox,
      create("span", "", file.name),
      create("span", "", extensionOf(file.name).toUpperCase()),
      create("span", "", formatSize(file.size)),
      create("span", "", describeCondition(file)),
      create("span", "", file.modified === null ? "" : formatDate(file.modified)),
    );
    row.role = "row";
    row.ariaRowIndex = String(position + 1);
    row.ariaCurrent = position === this.current ? "true" : null;
    row.style.top = `${String(position * ROW_HEIGHT)}px`;
    row.addEventListener("click", (event) => {
      if (event.target === checkbox) this.events.onSelect([file], !isSelected);
      else if (event.shiftKey && this.current >= 0) this.selectTo(position);
      this.focus(position);
    });
    return row;
  }

  private selectTo(position: number): void {
    const from = Math.min(this.current, position);
    const to = Math.max(this.current, position);
    this.events.onSelect(this.files.slice(from, to + 1), true);
  }

  private focus(position: number): void {
    const file = this.files[position];
    if (file === undefined) return;
    this.current = position;
    const top = position * ROW_HEIGHT;
    const bottom = top + ROW_HEIGHT - this.scroller.clientHeight;
    if (top < this.scroller.scrollTop) this.scroller.scrollTop = top;
    else if (bottom > this.scroller.scrollTop) this.scroller.scrollTop = bottom;
    this.render();
    this.events.onFocus(file);
  }

  private onKey(event: KeyboardEvent): void {
    const file = this.files[this.current];
    if (event.key === "ArrowDown") this.focus(this.current + 1);
    else if (event.key === "ArrowUp") this.focus(this.current - 1);
    else if (event.key === " " && file !== undefined) {
      this.events.onSelect([file], !this.selected.has(file.id));
    } else return;
    event.preventDefault();
  }
}
