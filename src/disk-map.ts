import { KIND_COLORS } from "./stats";
import { byId, create } from "./dom";
import { formatSize } from "./text";

/** In the order of `State` in `src-tauri/src/disk_map.rs`. */
const STATES = [
  { name: "In use", color: "#575054" },
  { name: "Free", color: "#211e21" },
  { name: "Free, searched", color: "#4a2b3a" },
  { name: "Deleted photos", color: KIND_COLORS.image },
  { name: "Deleted videos", color: KIND_COLORS.video },
] as const;

/** Every block of the disk in order, colored by what it holds. */
export class DiskMap {
  private readonly canvas = byId("disk-map", HTMLCanvasElement);
  private cells: readonly number[] = [];
  private sourceSize = 0;
  private columns = 1;
  /** Side of a cell with its gap, in device pixels. */
  private pitch = 1;

  constructor() {
    const legend = STATES.map(({ name, color }) => {
      const swatch = create("span", "swatch");
      swatch.style.background = color;
      return create("li", "", swatch, name);
    });
    byId("map-legend", HTMLUListElement).replaceChildren(...legend);
    this.canvas.addEventListener("pointermove", (event) => {
      this.describe(event);
    });
    new ResizeObserver(() => {
      this.draw();
    }).observe(this.canvas);
  }

  show(cells: readonly number[], sourceSize: number): void {
    this.cells = cells;
    this.sourceSize = sourceSize;
    this.canvas.title = "";
    this.draw();
  }

  private draw(): void {
    const width = Math.round(this.canvas.clientWidth * devicePixelRatio);
    const height = Math.round(this.canvas.clientHeight * devicePixelRatio);
    // Setting the size also clears the canvas.
    this.canvas.width = width;
    this.canvas.height = height;
    const context = this.canvas.getContext("2d");
    if (context === null || width === 0 || this.cells.length === 0) return;
    this.pitch = largestPitch(width, height, this.cells.length);
    this.columns = Math.floor(width / this.pitch);
    const side = Math.max(1, this.pitch - 1);
    for (const [index, state] of this.cells.entries()) {
      context.fillStyle = STATES[state]?.color ?? "transparent";
      const row = Math.floor(index / this.columns);
      context.beginPath();
      context.roundRect(
        (index % this.columns) * this.pitch,
        row * this.pitch,
        side,
        side,
        side / 2,
      );
      context.fill();
    }
  }

  private describe({ offsetX, offsetY }: PointerEvent): void {
    const column = Math.floor((offsetX * devicePixelRatio) / this.pitch);
    const row = Math.floor((offsetY * devicePixelRatio) / this.pitch);
    const index = row * this.columns + column;
    const state = STATES[this.cells[index] ?? -1];
    const isInside = column < this.columns && state !== undefined;
    const position = formatSize((index * this.sourceSize) / this.cells.length);
    this.canvas.title = isInside ? `${state.name}, at ${position}` : "";
  }
}

export function largestPitch(width: number, height: number, count: number): number {
  let pitch = Math.max(1, Math.floor(Math.sqrt((width * height) / count)));
  while (pitch > 1 && Math.floor(width / pitch) * Math.floor(height / pitch) < count) pitch -= 1;
  return pitch;
}
