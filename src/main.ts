import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  cancel,
  checkEvidence,
  chooseCase,
  chooseCaseToSave,
  chooseDestination,
  chooseEvidence,
  chooseImage,
  chooseImageFolder,
  chooseReference,
  createImage,
  type Depth,
  describeError,
  diagnose,
  type Drive,
  forgetLastCase,
  type FoundFile,
  isCommandError,
  lastCase,
  listDrives,
  listSnapshots,
  openCase,
  rebuildVideo,
  recoverFiles,
  type RecoverySummary,
  resumeScan,
  saveCase,
  saveReport,
  scanResult,
  type ScanResult,
  type ScanUpdate,
  type Snapshot,
  startScan,
  type Subject,
  verifyFiles,
} from "./backend";
import { ask } from "./ask";
import { byId, onClick, setText } from "./dom";
import { FilesPage } from "./files-page";
import {
  describeDrive,
  describeOutcome,
  nextStep,
  type Outcome,
  OverviewPage,
} from "./overview-page";
import { RecoveredPage } from "./recovered-page";
import { buildReport, type Recovery } from "./report";
import { Sidebar } from "./sidebar";
import { SnapshotsPage } from "./snapshots-page";
import { count, driveName, formatDate, formatNumber, formatSize } from "./text";

const appWindow = getCurrentWindow();

/** What is on screen, ready to be scanned. */
let shown: Subject | null = null;
/** Where the listed files come from, even once another drive is on screen. */
let scanned: Subject | null = null;
let drives: readonly Drive[] = [];
let isBusy = false;
/** The window goes away once the current task has stopped cleanly. */
let isClosing = false;

const sidebar = new Sidebar({
  onDrive: showDrive,
  onImage: openImage,
  onRefresh: loadDrives,
  onOpenCase: async (): Promise<void> => {
    await openSavedScan(await chooseCase());
  },
  onLastCase: async (): Promise<void> => {
    await openSavedScan(await lastCase());
  },
  onForget: forgetScan,
});
const filesPage = new FilesPage({ onRecover: recover, onRepair: repair, onVerify: verify });
const recoveredPage = new RecoveredPage(checkSavedEvidence);
const overviewPage = new OverviewPage({
  onScan: scan,
  onStop: cancel,
  onResume: resume,
  onSave: saveScan,
  onImage: imageDrive,
  onShowFiles: (): void => {
    sidebar.show("files");
  },
  onExplore: (kind, extension): void => {
    filesPage.explore(kind, extension);
    sidebar.show("files");
  },
});

const snapshotsPage = new SnapshotsPage({
  onCompare: compareSnapshot,
  onStop: cancel,
  onShowFiles: (): void => {
    sidebar.show("files");
  },
});

function setBusy(isWorking: boolean): void {
  isBusy = isWorking;
  sidebar.setBusy(isWorking);
  snapshotsPage.setBusy(isWorking);
  if (isClosing && !isWorking) void appWindow.destroy();
}

function showNotice(text: string, isProblem = true): void {
  const notice = byId("notice", HTMLElement);
  notice.hidden = text === "";
  notice.classList.toggle("news", !isProblem);
  setText("notice-text", text);
}

/** Runs `task`, explaining a failure to the user. Stopping on purpose is not one. */
async function attempt(task: () => Promise<void>): Promise<boolean> {
  showNotice("");
  try {
    await task();
    return true;
  } catch (error) {
    if (!isCommandError(error) || error.code !== "cancelled") showNotice(describeError(error));
    return false;
  }
}

function showDrive(drive: Drive): void {
  sidebar.show("overview");
  if (shown?.target.type === "drive" && shown.target.letter === drive.letter) return;
  const subject: Subject = {
    target: { type: "drive", letter: drive.letter },
    name: driveName(drive),
    details: describeDrive(drive),
  };
  shown = subject;
  showNotice("");
  sidebar.markDrive(drive.letter);
  overviewPage.showDrive(drive);
  void showDiagnosis(subject);
}

async function showDiagnosis(subject: Subject): Promise<void> {
  try {
    const diagnosis = await diagnose(subject.target);
    if (shown === subject && scanned !== subject) overviewPage.showDiagnosis(diagnosis);
  } catch {
    // The general advice stays on screen; a scan will explain what is wrong.
  }
}

async function loadDrives(): Promise<void> {
  await attempt(async () => {
    drives = await listDrives();
    sidebar.setDrives(drives);
    const [first] = drives;
    if (shown === null && first === undefined) overviewPage.showNoDrive();
    else if (shown === null && first !== undefined) showDrive(first);
    else if (shown?.target.type === "drive") sidebar.markDrive(shown.target.letter);
  });
  try {
    snapshotsPage.setSnapshots(drives, await listSnapshots());
  } catch {
    // Windows only tells administrators, and may have the feature turned off.
    snapshotsPage.setSnapshots(drives, null);
  }
}

/** `null` when it failed or was stopped. */
async function compareSnapshot(
  { letter, number, created }: Snapshot,
  onUpdate: (update: ScanUpdate) => void,
): Promise<ScanResult | null> {
  const subject: Subject = {
    target: { type: "snapshot", letter, number },
    name: `Drive ${letter}: on ${formatDate(created)}`,
    details: "Photos and videos that were there then and are gone today",
  };
  shown = subject;
  sidebar.markDrive("");
  return runScan(subject, "Comparison", null, (report) =>
    startScan(subject, "quick", (update) => {
      report(update);
      onUpdate(update);
    }),
  );
}

function showImage(path: string): void {
  const name = path.slice(path.lastIndexOf("\\") + 1);
  shown = { target: { type: "image", path }, name, details: path };
  sidebar.markDrive("");
}

async function openImage(): Promise<void> {
  const path = await chooseImage();
  if (path === null) return;
  showImage(path);
  await scan("deep");
}

async function scan(depth: Depth): Promise<void> {
  if (shown === null) return;
  const subject = shown;
  sidebar.show("overview");
  const name = depth === "quick" ? "Quick scan" : "Deep scan";
  await runScan(subject, name, depth, (onUpdate) => startScan(subject, depth, onUpdate));
}

async function resume(): Promise<void> {
  if (scanned === null) return;
  sidebar.show("overview");
  await runScan(scanned, "Deep scan", "deep", resumeScan);
}

/** `null` when it failed or was stopped. */
async function runScan(
  subject: Subject,
  name: string,
  depth: Depth | null,
  start: (onUpdate: (update: ScanUpdate) => void) => Promise<void>,
): Promise<ScanResult | null> {
  scanned = subject;
  setBusy(true);
  overviewPage.start(subject);
  filesPage.clear();
  setText("nav-files-count", "");
  const isComplete = await attempt(() =>
    start((update) => {
      overviewPage.update(update);
    }),
  );
  const title = `${name} ${isComplete ? "complete" : "stopped"}`;
  const result = await showResult(title, isComplete ? depth : null);
  sidebar.showLastCase((await lastCase()) !== null);
  setBusy(false);
  return isComplete ? result : null;
}

/** Also lists what a stopped scan had found so far. */
async function showResult(title: string, completed: Depth | null): Promise<ScanResult | null> {
  try {
    const result = await scanResult();
    scanned = result.subject;
    filesPage.show(result);
    setText("nav-files-count", formatNumber(result.files.length));
    overviewPage.showResult(result.subject, result);
    const recoverable = result.files.filter((file) => file.condition !== "lost").length;
    const outcome: Outcome = {
      title,
      files: result.files.length,
      recoverable,
      completed,
      skipped: result.skipped,
    };
    overviewPage.finish(describeOutcome(outcome), result.isResumable, nextStep(outcome));
    return result;
  } catch {
    // The drive could not even be opened: the notice already says why.
    overviewPage.finish(title, false, "quick-scan");
    return null;
  }
}

async function saveScan(): Promise<void> {
  if (scanned === null) return;
  const path = await chooseCaseToSave(scanned.name.replaceAll(/[^\w -]/gu, ""));
  if (path === null) return;
  if (await attempt(() => saveCase(path))) showNotice(`Scan saved to ${path}.`, false);
}

async function forgetScan(): Promise<void> {
  const isSure = await ask({
    title: "Forget the last scan?",
    text: "Its list of files is deleted from this computer. Files you recovered and scans you saved yourself stay.",
    action: "Forget Scan",
  });
  if (isSure && (await attempt(forgetLastCase))) sidebar.showLastCase(false);
}

async function openSavedScan(path: string | null): Promise<void> {
  if (path === null) return;
  setBusy(true);
  if (await attempt(() => openCase(path))) {
    sidebar.show("overview");
    await showResult("Saved scan opened", null);
    shown = scanned;
    sidebar.markDrive(shown?.target.type === "drive" ? shown.target.letter : "");
  }
  setBusy(false);
}

async function imageDrive(): Promise<void> {
  if (shown?.target.type !== "drive") return;
  const { letter } = shown.target;
  const folder = await chooseImageFolder();
  if (folder === null) return;
  const total = drives.find((drive) => drive.letter === letter)?.size ?? 0;
  const image = await work("Copying the drive", (report) =>
    createImage(letter, folder, (copied) => {
      report(`Copying the drive, ${formatSize(copied)} of ${formatSize(total)} done`);
    }),
  );
  if (image === null) return;
  showImage(image.path);
  await scan("deep");
  if (image.missingFrom !== null) {
    showNotice(
      `The drive stopped responding after ${formatSize(image.missingFrom)}. The image is incomplete, but it was kept and scanned.`,
    );
  } else if (image.unreadableBytes > 0) {
    showNotice(
      `${formatSize(image.unreadableBytes)} of the drive couldn’t be read. The log next to the image lists where.`,
    );
  }
}

/** Shows `label` and a Stop button while `task` runs. `null` when it failed. */
async function work<T>(
  label: string,
  task: (report: (status: string) => void) => Promise<T>,
): Promise<T | null> {
  const setWorking = (isWorking: boolean): void => {
    setBusy(isWorking);
    filesPage.setBusy(isWorking);
    overviewPage.setBusy(isWorking);
    byId("work", HTMLElement).hidden = !isWorking;
  };
  setText("work-status", label);
  setWorking(true);
  let result: T | null = null;
  await attempt(async () => {
    result = await task((status) => {
      setText("work-status", status);
    });
  });
  setWorking(false);
  return result;
}

async function verify(files: readonly FoundFile[]): Promise<void> {
  const total = formatNumber(files.length);
  await work("Verifying", async (report) => {
    const ids = files.map((file) => file.id);
    await verifyFiles(ids, (done) => {
      report(`Verified ${formatNumber(done)} of ${total}`);
    });
  });
  // A stopped check keeps the verdicts it reached.
  await attempt(async () => {
    const result = await scanResult();
    filesPage.update(result);
    overviewPage.showResult(result.subject, result);
  });
}

async function recover(chosen: readonly FoundFile[]): Promise<void> {
  const destination = await chooseDestination();
  if (destination === null || scanned === null) return;
  const source = scanned.name;
  const total = formatSize(chosen.reduce((size, file) => size + file.size, 0));
  const ids = chosen.map((file) => file.id);
  await work("Recovering", async (report) => {
    const summary = await recoverFiles(ids, destination, (copied) => {
      report(`Recovering ${formatSize(copied)} of ${total}`);
    });
    await conclude(summary, source, destination);
  });
}

async function repair(file: FoundFile): Promise<void> {
  if (scanned === null) return;
  const source = scanned.name;
  const reference = await chooseReference();
  if (reference === null) return;
  const destination = await chooseDestination();
  if (destination === null) return;
  await work("Rebuilding the video", async (report) => {
    const summary = await rebuildVideo(file.id, reference, destination, (searched) => {
      report(`Rebuilding the video, ${formatSize(searched)} of ${formatSize(file.size)} read`);
    });
    await conclude(summary, source, destination);
  });
}

async function conclude(
  summary: RecoverySummary,
  source: string,
  destination: string,
): Promise<void> {
  showNotice(problems(summary));
  if (summary.files.length > 0) {
    await present({ source, destination, date: new Date(), files: summary.files });
  }
}

async function present(recovery: Recovery): Promise<void> {
  let reportPath: string | null = null;
  try {
    reportPath = await saveReport(recovery.destination, buildReport(recovery));
  } catch (error) {
    showNotice(`The files were recovered, but not their report. ${describeError(error)}`);
  }
  recoveredPage.add(recovery, reportPath);
  sidebar.show("recovered");
}

function problems({ files, failures, interruption }: RecoverySummary): string {
  const parts: string[] = [];
  if (interruption !== null) parts.push(describeError(interruption));
  if (failures.length > 0) {
    const names = failures.slice(0, 3).map(({ name, reason }) => `${name} (${reason})`);
    parts.push(`${count(failures.length, "file")} failed: ${names.join(", ")}.`);
  }
  const holed = files.filter((file) => file.unreadableBytes > 0).length;
  if (holed > 0) {
    parts.push(
      `${count(holed, "file")} had sectors the disk couldn’t read, left blank in the copy.`,
    );
  }
  return parts.join(" ");
}

async function checkSavedEvidence(): Promise<void> {
  const path = await chooseEvidence();
  if (path === null) return;
  await attempt(async () => {
    recoveredPage.showCheck(await checkEvidence(path));
  });
}

onClick(byId("minimize", HTMLButtonElement), () => appWindow.minimize());
onClick(byId("maximize", HTMLButtonElement), () => appWindow.toggleMaximize());
onClick(byId("close", HTMLButtonElement), () => appWindow.close());
onClick(byId("stop-work", HTMLButtonElement), cancel);

async function closeSafely(): Promise<void> {
  const isSure = await ask({
    title: "Stop and close?",
    text: "Recovery is still working. Files already recovered are kept. The one being copied, or an unfinished disk image, is deleted.",
    action: "Stop and Close",
  });
  if (!isSure) return;
  isClosing = true;
  // The task may have ended while the question was on screen.
  if (isBusy) await cancel();
  else await appWindow.destroy();
}

void appWindow.onCloseRequested((event) => {
  // A second try goes through, in case the drive no longer answers.
  if (!isBusy || isClosing) return;
  event.preventDefault();
  void closeSafely();
});

/** A page reload leaves the previous task running in the background. */
async function begin(): Promise<void> {
  await cancel();
  sidebar.showLastCase((await lastCase()) !== null);
  await loadDrives();
}

void begin();
