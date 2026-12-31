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
  type ScanUpdate,
  type Snapshot,
  startScan,
  type Subject,
  verifyFiles,
} from "./backend";
import { ask } from "./ask";
import { DestinationPage, type Load } from "./destination-page";
import { byId, onClick, setText } from "./dom";
import { showCheck } from "./evidence";
import { FilesPage } from "./files-page";
import { describeDrive, type Method, MethodPage } from "./method-page";
import { RecoveredPage } from "./recovered-page";
import { buildReport } from "./report";
import { type Completed, describeOutcome, followUp, type Outcome, ScanPage } from "./scan-page";
import { SourcePage } from "./source-page";
import { count, driveName, formatDate, formatNumber, formatSize } from "./text";
import { type Next, openSteps, type Step, Wizard } from "./wizard";

const appWindow = getCurrentWindow();

/** The drive of the method step, or `null` when that step chooses a snapshot. */
let drive: Drive | null = null;
/** Whether the method step applies: an image or a saved scan skips it. */
let hasMethod = false;
/** Where the listed files come from. */
let scanned: Subject | null = null;
let scannedDrive: string | null = null;
let filesFound = 0;
let drives: readonly Drive[] = [];
let snapshots: readonly Snapshot[] | null = [];
let isBusy = false;
/** The window goes away once the current task has stopped cleanly. */
let isClosing = false;

const wizard = new Wizard(go, goOn);
const sourcePage = new SourcePage(refresh);
const methodPage = new MethodPage(refresh);
const scanPage = new ScanPage({
  onDeepScan: async (): Promise<void> => {
    if (scanned !== null) await scan(scanned, "deep");
  },
  onStop: cancel,
  onResume: resume,
  onSave: saveScan,
  onExplore: (kind, extension): void => {
    filesPage.explore(kind, extension);
    go("files");
  },
});
const filesPage = new FilesPage({ onSelection: refresh, onRepair: repair, onVerify: verify });
const destinationPage = new DestinationPage(chooseFolder);
const recoveredPage = new RecoveredPage();

function go(step: Step): void {
  wizard.show(step);
  refresh();
}

/** Brings the buttons and the path at the top in line with the answers so far. */
function refresh(): void {
  const chosen = filesPage.chosen().length;
  const open = openSteps({
    hasMethod,
    hasScan: scanned !== null,
    found: filesFound,
    chosen,
    recovered: recoveredPage.count,
  });
  wizard.update(open, nextOf(wizard.current, chosen), isBusy);
}

function nextOf(step: Step, chosen: number): Next {
  switch (step) {
    case "source":
      return { label: "Continue", isReady: sourcePage.chosen !== null };
    case "method":
      return { label: methodPage.nextLabel, isReady: methodPage.chosen !== null };
    case "scan":
      return { label: "Choose Files", isReady: filesFound > 0 };
    case "files":
      return {
        label: "Continue",
        isReady: chosen > 0,
        hint: "Select the files to recover first.",
      };
    case "destination": {
      const isReady = destinationPage.show(loadOf(filesPage.chosen()), drives);
      const isKnown = destinationPage.folder !== null;
      return { label: isKnown ? `Recover ${count(chosen, "File")}` : "Choose Folder…", isReady };
    }
    case "result":
      return { label: "Start Over", isReady: true };
  }
}

async function goOn(): Promise<void> {
  switch (wizard.current) {
    case "source":
      await openSource();
      break;
    case "method":
      if (methodPage.chosen !== null) await look(methodPage.chosen);
      break;
    case "scan":
      go("files");
      break;
    case "files":
      go("destination");
      break;
    case "destination":
      if (destinationPage.folder === null) await chooseFolder();
      else await recover(filesPage.chosen(), destinationPage.folder);
      break;
    case "result":
      go("source");
  }
}

function setBusy(isWorking: boolean): void {
  isBusy = isWorking;
  filesPage.setBusy(isWorking);
  refresh();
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

async function openSource(): Promise<void> {
  const source = sourcePage.chosen;
  switch (source?.type) {
    case "drive":
      showDrive(source.drive);
      break;
    case "snapshots":
      drive = null;
      methodPage.showSnapshots(snapshots ?? []);
      showMethod();
      break;
    case "image":
      await openImage();
      break;
    case "case":
      await openSavedScan(await chooseCase());
      break;
    case "lastCase":
      await openSavedScan(await lastCase());
      break;
    case undefined:
  }
}

function showDrive(chosen: Drive): void {
  drive = chosen;
  methodPage.showDrive(chosen);
  showMethod();
  void showDiagnosis(chosen);
}

function showMethod(): void {
  hasMethod = true;
  showNotice("");
  go("method");
}

async function showDiagnosis(chosen: Drive): Promise<void> {
  try {
    const { erasedPercent } = await diagnose({ type: "drive", letter: chosen.letter });
    if (drive === chosen) methodPage.showDiagnosis(erasedPercent);
  } catch {
    // The general advice stays on screen; a scan will explain what is wrong.
  }
}

async function loadDrives(): Promise<void> {
  await attempt(async () => {
    drives = await listDrives();
    sourcePage.setDrives(drives);
  });
  refresh();
  try {
    snapshots = await listSnapshots();
  } catch {
    // Windows only tells administrators, and may have the feature turned off.
    snapshots = null;
  }
  sourcePage.setSnapshots(snapshots);
}

async function look(method: Method): Promise<void> {
  if (method.type === "snapshot") {
    await compareSnapshot(method.snapshot);
  } else if (drive !== null) {
    if (method.type === "image") await imageDrive(drive);
    else await scan(subjectOf(drive), method.depth);
  }
}

function subjectOf(chosen: Drive): Subject {
  return {
    target: { type: "drive", letter: chosen.letter },
    name: driveName(chosen),
    details: describeDrive(chosen),
  };
}

async function compareSnapshot({ letter, number, created }: Snapshot): Promise<void> {
  const subject: Subject = {
    target: { type: "snapshot", letter, number },
    name: `Drive ${letter}: on ${formatDate(created)}`,
    details: "Photos and videos that were there then and are gone or changed today",
  };
  await runScan(subject, "Comparison", "comparison", (onUpdate) =>
    startScan(subject, "quick", onUpdate),
  );
}

async function openImage(): Promise<void> {
  const path = await chooseImage();
  if (path === null) return;
  hasMethod = false;
  await scanImage(path, path);
}

async function scanImage(path: string, details: string): Promise<void> {
  const name = path.slice(path.lastIndexOf("\\") + 1);
  await scan({ target: { type: "image", path }, name, details }, "deep");
}

async function scan(subject: Subject, depth: Depth): Promise<void> {
  const name = depth === "quick" ? "Quick scan" : "Deep scan";
  await runScan(subject, name, depth, (onUpdate) => startScan(subject, depth, onUpdate));
}

async function resume(): Promise<void> {
  if (scanned !== null) await runScan(scanned, "Deep scan", "deep", resumeScan);
}

async function runScan(
  subject: Subject,
  name: string,
  kind: Completed,
  start: (onUpdate: (update: ScanUpdate) => void) => Promise<void>,
): Promise<void> {
  scanned = subject;
  filesFound = 0;
  filesPage.clear();
  scanPage.start(subject);
  go("scan");
  setBusy(true);
  const isComplete = await attempt(() =>
    start((update) => {
      scanPage.update(update);
    }),
  );
  await showResult(`${name} ${isComplete ? "complete" : "stopped"}`, isComplete ? kind : null);
  sourcePage.showLastCase((await lastCase()) !== null);
  setBusy(false);
}

/** Also lists what a stopped scan had found so far. */
async function showResult(title: string, completed: Completed | null): Promise<void> {
  try {
    const result = await scanResult();
    const { files, subject, skipped, isResumable } = result;
    scanned = subject;
    scannedDrive = result.drive;
    filesFound = files.length;
    filesPage.show(result);
    scanPage.showResult(subject, result);
    const recoverable = files.filter((file) => file.condition !== "lost").length;
    const outcome: Outcome = { title, files: files.length, recoverable, completed, skipped };
    const isDrive = subject.target.type === "drive";
    scanPage.finish(describeOutcome(outcome), followUp(outcome, isDrive, isResumable));
  } catch {
    // The drive could not even be opened: the notice already says why.
    scanPage.finish(title, { canResume: false, canGoDeeper: false, isDeeperBetter: false });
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
  if (isSure && (await attempt(forgetLastCase))) sourcePage.showLastCase(false);
  refresh();
}

async function openSavedScan(path: string | null): Promise<void> {
  if (path === null) return;
  setBusy(true);
  if (await attempt(() => openCase(path))) {
    hasMethod = false;
    await showResult("Saved scan opened", null);
    go("scan");
  }
  setBusy(false);
}

async function imageDrive({ letter, size }: Drive): Promise<void> {
  const folder = await chooseImageFolder();
  if (folder === null) return;
  const image = await work("Copying the drive", (report) =>
    createImage(letter, folder, (copied) => {
      report(`Copying the drive, ${formatSize(copied)} of ${formatSize(size)} done`);
    }),
  );
  if (image === null) return;
  await scanImage(image.path, `${image.path}, SHA-256: ${image.sha256}`);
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
  const bar = byId("work", HTMLElement);
  setText("work-status", label);
  bar.hidden = false;
  setBusy(true);
  let result: T | null = null;
  await attempt(async () => {
    result = await task((status) => {
      setText("work-status", status);
    });
  });
  bar.hidden = true;
  setBusy(false);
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
    scanPage.showResult(result.subject, result);
  });
}

function loadOf(files: readonly FoundFile[]): Load {
  return {
    files: files.length,
    size: files.reduce((size, file) => size + file.size, 0),
    source: scanned?.name ?? "",
    letter: scannedDrive,
  };
}

async function chooseFolder(): Promise<void> {
  destinationPage.folder = (await chooseDestination()) ?? destinationPage.folder;
  refresh();
}

async function recover(chosen: readonly FoundFile[], destination: string): Promise<void> {
  const { size, source } = loadOf(chosen);
  const ids = chosen.map((file) => file.id);
  await work("Recovering", async (report) => {
    const summary = await recoverFiles(ids, destination, (copied) => {
      report(`Recovering ${formatSize(copied)} of ${formatSize(size)}`);
    });
    await conclude(summary, source, destination);
  });
}

async function repair(file: FoundFile): Promise<void> {
  const { source } = loadOf([file]);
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
  if (summary.files.length === 0) return;
  const recovery = { source, destination, date: new Date(), files: summary.files };
  let reportPath: string | null = null;
  try {
    reportPath = await saveReport(destination, buildReport(recovery));
  } catch (error) {
    showNotice(`The files were recovered, but not their report. ${describeError(error)}`);
  }
  recoveredPage.add(recovery, reportPath);
  go("result");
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
    showCheck(await checkEvidence(path));
  });
}

onClick(byId("refresh", HTMLButtonElement), loadDrives);
onClick(byId("check-evidence", HTMLButtonElement), checkSavedEvidence);
onClick(byId("forget-case", HTMLButtonElement), forgetScan);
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
  go("source");
  await cancel();
  sourcePage.showLastCase((await lastCase()) !== null);
  await loadDrives();
}

void begin();
