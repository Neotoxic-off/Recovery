import { describe, expect, it } from "vitest";
import type { FoundFile } from "./backend";
import { type Filters, type Sort, visibleFiles } from "./filters";

const file = (id: number, changes: Partial<FoundFile>): FoundFile => ({
  id,
  name: `IMG_${String(id)}.jpg`,
  folder: "Photos",
  kind: "image",
  size: 1000,
  modified: null,
  modifiedIsLocal: false,
  condition: "good",
  flaw: null,
  verdict: null,
  metadata: { taken: null, camera: null, place: null },
  origin: "filesystem",
  position: 0,
  fragments: 1,
  ...changes,
});

const files = [
  file(0, { name: "IMG_10.jpg", modified: 100 }),
  file(1, { name: "IMG_9.JPG", size: 5000, folder: "Été" }),
  file(2, { name: "clip.mp4", kind: "video", modified: 200, condition: "partial" }),
  file(3, { name: "gone.png", condition: "lost" }),
];

const everything: Filters = { kind: "all", condition: "all", extension: "", search: "" };
const byName: Sort = { column: "name", descending: false };

describe("visibleFiles", () => {
  it.each<[string, Partial<Filters>, number[]]>([
    ["everything", {}, [2, 3, 1, 0]],
    ["one kind", { kind: "video" }, [2]],
    ["one condition", { condition: "good" }, [1, 0]],
    ["recoverable files, damaged included", { condition: "recoverable" }, [2, 1, 0]],
    ["one extension in any case", { extension: "jpg" }, [1, 0]],
    ["folders matching in any case", { search: " été " }, [1]],
  ])("keeps %s", (_, changes, expected) => {
    const visible = visibleFiles(files, { ...everything, ...changes }, byName);
    expect(visible.map(({ id }) => id)).toEqual(expected);
  });

  it.each<[Sort, number[]]>([
    [{ column: "name", descending: true }, [0, 1, 3, 2]],
    [{ column: "size", descending: true }, [1, 0, 2, 3]],
    [{ column: "modified", descending: true }, [2, 0, 1, 3]],
    [{ column: "condition", descending: false }, [0, 1, 2, 3]],
    [{ column: "extension", descending: false }, [0, 1, 2, 3]],
  ])("sorts by %o", (sort, expected) => {
    expect(visibleFiles(files, everything, sort).map(({ id }) => id)).toEqual(expected);
  });
});
