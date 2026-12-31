/** Commands of the Rust side. The types mirror `src-tauri/src/views.rs`. */
import { Channel, invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";

export interface Drive {
  readonly letter: string;
  readonly label: string;
  readonly filesystem: string;
  readonly size: number;
  readonly free: number;
  readonly isSsd: boolean;
  readonly isSystem: boolean;
}

export type Kind = "image" | "video";
export type Condition = "good" | "partial" | "lost";
export type Stage = "index" | "check" | "search";
export type Depth = "quick" | "deep";

export type Flaw =
  | "overwritten"
  | "partlyOverwritten"
  | "erased"
  | "replaced"
  | "incomplete"
  | "doubtful"
  | "reassembled"
  | "unrecognized";

/** Result of reading a whole file, not just its structure. */
export type Verdict =
  | { readonly state: "verified" | "consistent" | "unchecked" }
  | { readonly state: "damaged"; readonly intactPercent: number | null };

export interface Tally {
  readonly files: number;
  readonly size: number;
}

export interface ExtensionStats extends Readonly<Record<Condition, Tally>> {
  readonly extension: string;
  readonly kind: Kind;
}

export interface Figures {
  readonly sourceSize: number;
  readonly stats: readonly ExtensionStats[];
  /** State of each cell of the disk map. */
  readonly cells: readonly number[];
}

export interface ScanUpdate extends Figures {
  readonly stage: Stage;
  readonly done: number;
  readonly total: number;
}

export type Origin = "filesystem" | "signature" | "snapshot" | "thumbnail";

/** What the file says about itself. */
export interface Metadata {
  /** By the clock of the camera, or followed by `UTC`. */
  readonly taken: string | null;
  readonly camera: string | null;
  /** Latitude and longitude in degrees. */
  readonly place: readonly [number, number] | null;
}

/** An earlier state of a drive, kept by Windows. */
export interface Snapshot {
  readonly letter: string;
  readonly number: number;
  readonly created: number;
}

/** Numbers missing from a series of file names. */
export interface Gap {
  readonly folder: string;
  readonly first: string;
  readonly last: string;
  readonly count: number;
}

export interface FoundFile {
  readonly id: number;
  readonly name: string;
  readonly folder: string;
  readonly kind: Kind;
  readonly size: number;
  readonly modified: number | null;
  /** Written as a clock showed it, without its time zone. */
  readonly modifiedIsLocal: boolean;
  readonly condition: Condition;
  readonly flaw: Flaw | null;
  readonly verdict: Verdict | null;
  readonly metadata: Metadata;
  readonly origin: Origin;
  /** Place on the disk in bytes, or `null` for a file held in the NTFS table. */
  readonly position: number | null;
  readonly fragments: number;
}

export interface RecoveredFile extends FoundFile {
  /** Whether these are the bytes of the source, or made from a part of them. */
  readonly copy: "original" | "preview" | "rebuilt";
  readonly path: string;
  readonly sha256: string;
  /** Bytes the disk could not read, replaced by zeros in the copy. */
  readonly unreadableBytes: number;
}

export interface ScanResult extends Figures {
  readonly scan: number;
  readonly subject: Subject;
  readonly isResumable: boolean;
  /** Deleted files left out because they are compressed or encrypted. */
  readonly skipped: number;
  /** Letter of the drive the files come from, even through an image of it. */
  readonly drive: string | null;
  readonly gaps: readonly Gap[];
  readonly files: readonly FoundFile[];
}

export type Target =
  | { readonly type: "drive"; readonly letter: string }
  | { readonly type: "snapshot"; readonly letter: string; readonly number: number }
  | { readonly type: "image"; readonly path: string };

/** What is scanned, and how pages and reports name it. */
export interface Subject {
  readonly target: Target;
  readonly name: string;
  readonly details: string;
}

export interface Diagnosis {
  readonly free: number;
  readonly erasedPercent: number;
}

export interface DiskImage {
  readonly path: string;
  readonly sha256: string;
  readonly unreadableBytes: number;
  /** Where the drive stopped responding, or `null` for a whole copy. */
  readonly missingFrom: number | null;
}

export interface EvidenceCheck {
  readonly signer: "thisComputer" | "anotherComputer" | "nobody";
  readonly publicKey: string;
  readonly intact: number;
  readonly changed: readonly string[];
  readonly missing: readonly string[];
}

export interface CommandError {
  readonly code: string;
  readonly detail: string;
}

export interface RecoverySummary {
  readonly files: readonly RecoveredFile[];
  readonly failures: readonly { readonly name: string; readonly reason: string }[];
  readonly interruption: CommandError | null;
}

export const listDrives = (): Promise<Drive[]> => invoke("list_drives");
export const listSnapshots = (): Promise<Snapshot[]> => invoke("list_snapshots");
export const scanResult = (): Promise<ScanResult> => invoke("scan_result");
export const diagnose = (target: Target): Promise<Diagnosis> => invoke("diagnose", { target });
export const saveCase = (path: string): Promise<void> => invoke("save_case", { path });
export const openCase = (path: string): Promise<void> => invoke("open_case", { path });
/** Path of the scan saved automatically, if there is one. */
export const lastCase = (): Promise<string | null> => invoke("last_case");
export const forgetLastCase = (): Promise<void> => invoke("forget_last_case");
export const checkEvidence = (path: string): Promise<EvidenceCheck> =>
  invoke("check_evidence", { path });
export const cancel = (): Promise<void> => invoke("cancel");
export const reveal = (path: string): Promise<void> => invoke("reveal", { path });

export function startScan(
  subject: Subject,
  depth: Depth,
  onUpdate: (update: ScanUpdate) => void,
): Promise<void> {
  return invoke("start_scan", { subject, depth, updates: new Channel(onUpdate) });
}

export function resumeScan(onUpdate: (update: ScanUpdate) => void): Promise<void> {
  return invoke("resume_scan", { updates: new Channel(onUpdate) });
}

export function createImage(
  letter: string,
  folder: string,
  onCopied: (bytes: number) => void,
): Promise<DiskImage> {
  return invoke("create_image", { letter, folder, copied: new Channel(onCopied) });
}

/** Reads whole files; the verdicts are then part of the scan result. */
export function verifyFiles(
  ids: readonly number[],
  onChecked: (done: number) => void,
): Promise<void> {
  return invoke("verify_files", { ids, checked: new Channel(onChecked) });
}

export function recoverFiles(
  ids: readonly number[],
  destination: string,
  onCopied: (bytes: number) => void,
): Promise<RecoverySummary> {
  return invoke("recover_files", { ids, destination, copied: new Channel(onCopied) });
}

/** Rebuilds a cut video on the model of a healthy one from the same camera. */
export function rebuildVideo(
  id: number,
  reference: string,
  destination: string,
  onSearched: (bytes: number) => void,
): Promise<RecoverySummary> {
  const searched = new Channel(onSearched);
  return invoke("rebuild_video", { id, reference, destination, searched });
}

/** Returns the path of the report. */
export function saveReport(destination: string, text: string): Promise<string> {
  return invoke("save_report", { destination, text });
}

export const chooseImage = (): Promise<string | null> =>
  open({
    title: "Open Disk Image",
    filters: [
      { name: "Raw disk image", extensions: ["img", "dd", "raw", "bin", "001"] },
      { name: "Windows thumbnail cache", extensions: ["db"] },
      { name: "All files", extensions: ["*"] },
    ],
  });

const CASE_FILTERS = [{ name: "Saved scan", extensions: ["recovery"] }];

export const chooseCase = (): Promise<string | null> =>
  open({ title: "Open Saved Scan", filters: CASE_FILTERS });

export const chooseCaseToSave = (name: string): Promise<string | null> =>
  save({ title: "Save Scan", defaultPath: `${name}.recovery`, filters: CASE_FILTERS });

export const chooseEvidence = (): Promise<string | null> =>
  open({ title: "Check Evidence", filters: [{ name: "Signed evidence", extensions: ["json"] }] });

export const chooseImageFolder = (): Promise<string | null> =>
  open({ title: "Choose Where to Save the Disk Image", directory: true });

export const chooseReference = (): Promise<string | null> =>
  open({
    title: "Choose a Healthy Video from the Same Camera",
    filters: [{ name: "Video", extensions: ["mp4", "mov", "m4v", "3gp", "insv"] }],
  });

export const chooseDestination = (): Promise<string | null> =>
  open({ title: "Choose Where to Save Recovered Files", directory: true });

export const foundUrl = (scan: number, file: FoundFile): string =>
  `http://preview.localhost/scan/${String(scan)}/${String(file.id)}`;

export const recoveredUrl = (file: RecoveredFile): string =>
  `http://preview.localhost/recovered/${String(file.id)}`;

const ERROR_MESSAGES: Readonly<Record<string, string>> = {
  accessDenied:
    "Windows denied access. Reopen Recovery as administrator, or choose a different folder.",
  busy: "A scan or a recovery is already running.",
  cancelled: "Stopped.",
  changed:
    "This saved scan is of another drive, or the drive was formatted since. Nothing was opened.",
  diskFull: "The destination drive is full. Free up space or choose another drive.",
  remoteImage:
    "This saved scan points to a disk image on another computer, so it was not opened. Open the image itself with Disk Image if you trust it.",
  sameDrive:
    "That folder is on the drive you scanned. Saving there could erase the files you want back, so choose another drive.",
};

export function isCommandError(error: unknown): error is CommandError {
  return typeof error === "object" && error !== null && "code" in error && "detail" in error;
}

export function describeError(error: unknown): string {
  if (!isCommandError(error)) return `Something unexpected happened: ${String(error)}`;
  return ERROR_MESSAGES[error.code] ?? `The drive didn’t respond as expected: ${error.detail}`;
}
