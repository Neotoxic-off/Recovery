import { createSvg } from "./dom";
import type { Segment } from "./stats";

/** A circle the capsules lie on. */
export interface Ring {
  readonly radius: number;
  readonly width: number;
}

const KIND_RING: Ring = { radius: 74, width: 14 };
const EXTENSION_RING: Ring = { radius: 106, width: 26 };
const CONDITION_RING: Ring = { radius: 141, width: 14 };
/** How full a drive is, before a scan. */
const USAGE_RING: Ring = { radius: 130, width: 22 };
/** Space between neighbours. */
const GAP = 3;
/** Small shares keep most of their length. */
const MAX_GAP_SHARE = 0.3;
/** An arc cannot start and end at the same point, once rounded to 0.01. */
const FULL_TURN = 0.9999;

function point(radius: number, turn: number): string {
  const angle = (turn - 0.25) * 2 * Math.PI;
  return `${(radius * Math.cos(angle)).toFixed(2)} ${(radius * Math.sin(angle)).toFixed(2)}`;
}

/** The middle line of a capsule and its width. A share shorter than the ring is wide is a dot. */
export function capsule(
  { radius, width }: Ring,
  { start, end }: Sweep,
): { readonly path: string; readonly width: number } {
  const turn = 2 * Math.PI * radius;
  const length = (end - start) * turn;
  const isFull = end - start >= FULL_TURN;
  const room = length - Math.min(GAP, length * MAX_GAP_SHARE);
  const fitted = Math.min(width, room);
  // The round ends reach half a width further.
  const inset = isFull ? 0 : (length - room + fitted) / 2 / turn;
  const [from, to] = [start + inset, isFull ? start + FULL_TURN : end - inset];
  const large = to - from > 0.5 ? 1 : 0;
  const path = `M${point(radius, from)}A${String(radius)} ${String(radius)} 0 ${String(large)} 1 ${point(radius, to)}`;
  return { path, width: fitted };
}

function ringOf({ condition, extension }: Segment): Ring {
  if (condition !== null) return CONDITION_RING;
  return extension === "" ? KIND_RING : EXTENSION_RING;
}

/** Angles in fractions of a full turn. */
export interface Sweep {
  readonly start: number;
  readonly end: number;
}

/** Fast at first, then settling, for `progress` from 0 to 1. */
export function between(from: Sweep, to: Sweep, progress: number): Sweep {
  const eased = 1 - (1 - progress) ** 3;
  const mix = (first: number, last: number): number => first + (last - first) * eased;
  return { start: mix(from.start, to.start), end: mix(from.end, to.end) };
}

/** A shape on its way from one place to another. */
interface Shape {
  readonly path: SVGPathElement;
  readonly ring: Ring;
  segment: Segment | null;
  from: Sweep;
  to: Sweep;
  current: Sweep;
}

const DURATION = 500;

export interface SunburstEvents {
  readonly onHover: (segment: Segment | null) => void;
  readonly onChoose: (segment: Segment) => void;
}

export class Sunburst {
  private shapes = new Map<string, Shape>();
  private started = 0;
  private frame = 0;
  private readonly reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");

  constructor(
    private readonly svg: SVGSVGElement,
    private readonly events: SunburstEvents,
  ) {
    svg.addEventListener("pointerleave", () => {
      events.onHover(null);
    });
  }

  show(segments: readonly Segment[]): void {
    this.keep(new Set(segments.map(keyOf)));
    for (const segment of segments) {
      const shape = this.place(keyOf(segment), ringOf(segment), "segment", segment);
      shape.segment = segment;
      shape.path.style.color = segment.color;
      shape.path.style.setProperty("--strength", String(segment.opacity));
    }
    this.start();
  }

  /** Before a scan: how full the drive is. */
  showUsage(used: number): void {
    this.keep(new Set(["track", "used"]));
    const track = this.place("track", USAGE_RING, "track", { start: 0, end: 1 });
    track.current = track.to;
    this.place("used", USAGE_RING, "used", { start: 0, end: used });
    this.start();
  }

  private keep(keys: ReadonlySet<string>): void {
    for (const [key, { path }] of this.shapes) {
      if (keys.has(key)) continue;
      path.remove();
      this.shapes.delete(key);
    }
  }

  /** Sends a shape to its place; a new one opens from its first side. */
  private place(key: string, ring: Ring, className: string, { start, end }: Sweep): Shape {
    const to = { start, end };
    const known = this.shapes.get(key);
    if (known !== undefined) {
      known.to = to;
      return known;
    }
    const path = createSvg("path", { class: className });
    const closed = { start, end: start };
    const shape: Shape = { path, ring, segment: null, from: closed, to, current: closed };
    path.addEventListener("pointerenter", () => {
      this.events.onHover(shape.segment);
    });
    path.addEventListener("click", () => {
      if (shape.segment !== null) this.events.onChoose(shape.segment);
    });
    this.shapes.set(key, shape);
    this.svg.append(path);
    return shape;
  }

  private start(): void {
    for (const shape of this.shapes.values()) shape.from = shape.current;
    this.started = performance.now();
    cancelAnimationFrame(this.frame);
    this.draw(this.reducedMotion.matches ? 1 : 0);
  }

  private draw(progress: number): void {
    for (const shape of this.shapes.values()) {
      shape.current = between(shape.from, shape.to, progress);
      const { path, width } = capsule(shape.ring, shape.current);
      shape.path.setAttribute("d", path);
      shape.path.setAttribute("stroke-width", width.toFixed(2));
    }
    if (progress === 1) return;
    this.frame = requestAnimationFrame(() => {
      this.draw(Math.min(1, Math.max(0, performance.now() - this.started) / DURATION));
    });
  }
}

function keyOf({ kind, extension, condition }: Segment): string {
  return [kind, extension, condition ?? ""].join("/");
}
