import type { FoundFile } from "./backend";
import { byId, create } from "./dom";
import { describeCondition, extensionOf, formatDate, formatSize } from "./text";

const ROW_HEIGHT = 30;
const EXTRA_ROWS = 8;

export interface FileTableEvents {
  readonly onFocus: (file: FoundFile) => void;
  readonly onSelect: (files: readonly FoundFile[], selected: boolean) => void;
}

/** A list of any length: only the rows on screen exist. */
export class FileTable {
  private readonly scroller = byId("file-table", HTMLElement);
  private readonly body = create("div", "table-body");
  private files: readonly FoundFile[] = [];
  private selected: ReadonlySet<number> = new Set();
  private current = -1;

  constructor(
    private readonly grid: HTMLElement,
    private readonly events: FileTableEvents,
  ) {
    this.scroller.append(this.body);
    this.scroller.addEventListener("scroll", () => {
      this.render();
    });
    grid.addEventListener("keydown", (event) => {
      // The sort buttons are in the grid too, and keep their own keys.
      if (event.target === grid) this.onKey(event);
    });
    new ResizeObserver(() => {
      this.render();
    }).observe(this.scroller);
  }

  show(files: readonly FoundFile[], selected: ReadonlySet<number>): void {
    this.files = files;
    this.selected = selected;
    this.current = -1;
    this.scroller.scrollTop = 0;
    // The header counts as a row.
    this.grid.ariaRowCount = String(files.length + 1);
    this.grid.removeAttribute("aria-activedescendant");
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
      create("span", "", checkbox),
      create("span", "", file.name),
      create("span", "", extensionOf(file.name).toUpperCase()),
      create("span", "", formatSize(file.size)),
      create("span", "", describeCondition(file)),
      create("span", "", file.modified === null ? "" : formatDate(file.modified)),
    );
    for (const cell of row.children) cell.role = "gridcell";
    row.role = "row";
    row.id = rowId(position);
    row.ariaRowIndex = String(position + 2);
    row.ariaSelected = String(isSelected);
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
    this.grid.setAttribute("aria-activedescendant", rowId(position));
    this.events.onFocus(file);
  }

  private destination(key: string): number | null {
    const page = Math.max(1, Math.floor(this.scroller.clientHeight / ROW_HEIGHT) - 1);
    const moves: Readonly<Record<string, number>> = {
      ArrowDown: this.current + 1,
      ArrowUp: this.current - 1,
      PageDown: this.current + page,
      PageUp: this.current - page,
      Home: 0,
      End: this.files.length - 1,
    };
    return moves[key] ?? null;
  }

  private onKey(event: KeyboardEvent): void {
    const file = this.files[this.current];
    const target = this.destination(event.key);
    if (target !== null) this.focus(Math.min(Math.max(target, 0), this.files.length - 1));
    else if (event.key === " " && file !== undefined) {
      this.events.onSelect([file], !this.selected.has(file.id));
    } else return;
    event.preventDefault();
  }
}

function rowId(position: number): string {
  return `file-row-${String(position)}`;
}
