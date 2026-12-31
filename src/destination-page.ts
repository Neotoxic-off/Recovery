import type { Drive } from "./backend";
import { byId, onClick, setText } from "./dom";
import { count, formatSize } from "./text";

export interface Load {
  readonly files: number;
  readonly size: number;
  /** Name of the drive or image the files come from. */
  readonly source: string;
  /** Letter of the drive they come from, when it is one. */
  readonly letter: string | null;
}

/** Fifth step: where to save the chosen files. */
export class DestinationPage {
  folder: string | null = null;

  constructor(onChoose: () => Promise<void>) {
    onClick(byId("choose-folder", HTMLButtonElement), onChoose);
  }

  /** Whether the files can go to the chosen folder. */
  show(load: Load, drives: readonly Drive[]): boolean {
    const { files, size, source } = load;
    setText("destination-help", `${count(files, "file")}, ${formatSize(size)}, from ${source}`);
    byId("choose-folder", HTMLButtonElement).hidden = this.folder === null;
    setText("destination-folder", this.folder ?? "No folder chosen yet");
    const problem = this.folder === null ? null : findProblem(this.folder, load, drives);
    byId("destination-problem", HTMLElement).hidden = problem === null;
    setText("destination-problem", problem?.text ?? "");
    return problem?.isBlocking !== true;
  }
}

export interface Problem {
  readonly text: string;
  readonly isBlocking: boolean;
}

export function findProblem(
  folder: string,
  { size, letter }: Load,
  drives: readonly Drive[],
): Problem | null {
  const target = /^[a-z](?=:)/iu.exec(folder)?.[0].toUpperCase();
  if (target === undefined) return null;
  if (target === letter?.toUpperCase()) {
    const text =
      "The files come from this drive: saving here could destroy them. Choose another drive.";
    return { text, isBlocking: true };
  }
  const drive = drives.find((candidate) => candidate.letter === target);
  if (drive === undefined || drive.free >= size) return null;
  // The space was measured when the drives were listed, so it may have changed.
  const text = `Drive ${target}: had only ${formatSize(drive.free)} free. Make room, or choose another drive.`;
  return { text, isBlocking: false };
}
