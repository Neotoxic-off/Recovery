use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use recovery_core::{
    Cancellable, Condition, ContentReader, Depth, Diagnosis, Failure, Report, Source, repair_video,
};
use tauri::async_runtime::spawn_blocking;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager};

use crate::case::{Case, Subject, Target};
use crate::drives::{self, Drive, Snapshot};
use crate::error::{CommandError, CommandResult, ErrorCode};
use crate::evidence::{self, Check};
use crate::location::is_on_drive;
use crate::scanning::{self, UPDATE_INTERVAL};
use crate::session::{Session, Workspace};
use crate::views::{
    Figures, FileView, ImageView, RecoveredView, RecoverySummary, ScanResult, ScanUpdate,
};

#[tauri::command]
pub async fn list_drives(app: AppHandle) -> CommandResult<Vec<Drive>> {
    let drives = spawn_blocking(drives::list).await??;
    app.state::<Workspace>().drives.lock()?.clone_from(&drives);
    Ok(drives)
}

/// Earlier states of the drives, kept by Windows.
#[tauri::command]
pub async fn list_snapshots() -> CommandResult<Vec<Snapshot>> {
    Ok(spawn_blocking(drives::list_snapshots).await??)
}

/// Runs beside other tasks: it only reads for a moment.
#[tauri::command]
pub async fn diagnose(app: AppHandle, target: Target) -> CommandResult<Diagnosis> {
    spawn_blocking(move || {
        let source = scanning::open(&app.state::<Workspace>(), &target)?;
        Ok(recovery_core::diagnose(&source)?)
    })
    .await?
}

#[tauri::command]
pub async fn start_scan(
    app: AppHandle,
    subject: Subject,
    depth: Depth,
    updates: Channel<ScanUpdate>,
) -> CommandResult<()> {
    let backup = backup_path(&app)?;
    run_alone(app, move |workspace| scanning::start(workspace, subject, depth, backup, &updates))
        .await
}

#[tauri::command]
pub async fn resume_scan(app: AppHandle, updates: Channel<ScanUpdate>) -> CommandResult<()> {
    let backup = backup_path(&app)?;
    run_alone(app, move |workspace| scanning::go_on(workspace, backup, &updates)).await
}

/// The latest scan: complete, stopped or opened from a file.
#[tauri::command]
pub async fn scan_result(app: AppHandle) -> CommandResult<ScanResult> {
    let workspace = app.state::<Workspace>();
    let session = workspace.session.read()?;
    let Session { id, case, .. } = session.as_ref().ok_or_else(nothing_scanned)?;
    let files = case.files.iter().enumerate().map(|(id, file)| FileView::new(id, file));
    Ok(ScanResult {
        scan: *id,
        subject: case.subject.clone(),
        is_resumable: case.is_resumable(),
        gaps: case.gaps.clone(),
        skipped: case.skipped,
        drive: case.drive(),
        figures: Figures::new(case),
        files: files.collect(),
    })
}

#[tauri::command]
pub async fn save_case(app: AppHandle, path: PathBuf) -> CommandResult<()> {
    let workspace = app.state::<Workspace>();
    let session = workspace.session.read()?;
    let case = &session.as_ref().ok_or_else(nothing_scanned)?.case;
    refuse_scanned_drive(case.drive(), path.parent().unwrap_or(&path))?;
    Ok(case.save(&path)?)
}

#[tauri::command]
pub async fn open_case(app: AppHandle, path: PathBuf) -> CommandResult<()> {
    run_alone(app, move |workspace| {
        let mut case = Case::load(&path)?;
        if case.names_remote_image(&path) {
            return Err(CommandError::new(ErrorCode::RemoteImage, &case.subject.name));
        }
        let source = scanning::open(workspace, &case.subject.target)?;
        if !case.matches(&source)? {
            return Err(CommandError::new(ErrorCode::Changed, &case.subject.name));
        }
        case.image_of = scanning::imaged_drive(workspace, &case);
        let id = workspace.last_session.fetch_add(1, Ordering::Relaxed) + 1;
        *workspace.session.write()? = Some(Session { id, source: Arc::new(source), case });
        Ok(())
    })
    .await
}

/// Path of the scan saved automatically, if there is one.
#[tauri::command]
pub async fn last_case(app: AppHandle) -> CommandResult<Option<PathBuf>> {
    Ok(Some(backup_path(&app)?).filter(|path| path.exists()))
}

/// Deletes the scan saved automatically.
#[tauri::command]
pub async fn forget_last_case(app: AppHandle) -> CommandResult<()> {
    let backup = backup_path(&app)?;
    run_alone(app, move |_| Ok(Case::forget(&backup)?)).await
}

#[tauri::command]
pub async fn create_image(
    app: AppHandle,
    letter: char,
    folder: PathBuf,
    copied: Channel<u64>,
) -> CommandResult<ImageView> {
    run_alone(app, move |workspace| {
        refuse_scanned_drive(Some(letter), &folder)?;
        let source = scanning::open(workspace, &Target::Drive { letter })?;
        let input = Cancellable { input: &source, cancelled: &workspace.cancelled };
        let mut report = every_interval(workspace, &copied);
        let name = format!("drive-{letter}");
        let image = recovery_core::create_image(&input, &folder, &name, &mut report)?;
        let unreadable_bytes = image.unreadable.iter().map(|place| place.end - place.start).sum();
        Ok(ImageView {
            path: image.path,
            sha256: image.sha256,
            unreadable_bytes,
            missing_from: image.missing_from,
        })
    })
    .await
}

/// Reads whole files from the source; `checked` receives how many are done.
#[tauri::command]
pub async fn verify_files(
    app: AppHandle,
    ids: Vec<usize>,
    checked: Channel<u64>,
) -> CommandResult<()> {
    run_alone(app, move |workspace| {
        for (done, id) in (1..).zip(ids) {
            let (source, file) = {
                let session = workspace.session.read()?;
                let session = session.as_ref().ok_or_else(nothing_scanned)?;
                let Some(file) = session.case.files.get(id) else { continue };
                (Arc::clone(&session.source), file.clone())
            };
            if file.condition == Condition::Lost {
                continue;
            }
            let input = Cancellable { input: &*source, cancelled: &workspace.cancelled };
            let content = ContentReader::new(&input, &file.content, file.size);
            let verdict = recovery_core::verify(&content, &file)?;
            if let Some(session) = workspace.session.write()?.as_mut() {
                session.case.files[id].set_verdict(verdict);
            }
            checked.send(done)?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn recover_files(
    app: AppHandle,
    ids: Vec<usize>,
    destination: PathBuf,
    copied: Channel<u64>,
) -> CommandResult<RecoverySummary> {
    let keys = app.path().app_local_data_dir()?;
    run_alone(app, move |workspace| recover(workspace, &ids, &destination, &keys, &copied)).await
}

/// Rebuilds a cut video on the model of a healthy one from the same camera.
#[tauri::command]
pub async fn rebuild_video(
    app: AppHandle,
    id: usize,
    reference: PathBuf,
    destination: PathBuf,
    searched: Channel<u64>,
) -> CommandResult<RecoverySummary> {
    let keys = app.path().app_local_data_dir()?;
    run_alone(app, move |workspace| {
        repair(workspace, id, &reference, &destination, &keys, &searched)
    })
    .await
}

#[tauri::command]
pub async fn cancel(app: AppHandle) {
    app.state::<Workspace>().cancelled.store(true, Ordering::Relaxed);
}

#[tauri::command]
pub async fn save_report(
    app: AppHandle,
    destination: PathBuf,
    text: String,
) -> CommandResult<PathBuf> {
    if let Some(session) = app.state::<Workspace>().session.read()?.as_ref() {
        refuse_scanned_drive(session.case.drive(), &destination)?;
    }
    Ok(recovery_core::save_report(&destination, &text)?)
}

#[tauri::command]
pub async fn check_evidence(app: AppHandle, path: PathBuf) -> CommandResult<Check> {
    let keys = app.path().app_local_data_dir()?;
    spawn_blocking(move || Ok(evidence::check(&path, evidence::known_key(&keys)?.as_ref())?))
        .await?
}

/// Opens a folder, or the folder of a file with that file selected.
#[tauri::command]
pub async fn reveal(path: PathBuf) -> CommandResult<()> {
    let root = std::env::var("SystemRoot").map_err(io::Error::other)?;
    let mut explorer = Command::new(format!(r"{root}\explorer.exe"));
    if path.is_dir() {
        explorer.arg(path).spawn()?;
    } else {
        // Without `/select`, Explorer would open the file, or run it.
        explorer.raw_arg(format!("/select,\"{}\"", path.display())).spawn()?;
    }
    Ok(())
}

/// Runs disk work away from the interface thread, one task at a time.
async fn run_alone<T: Send + 'static>(
    app: AppHandle,
    task: impl FnOnce(&Workspace) -> CommandResult<T> + Send + 'static,
) -> CommandResult<T> {
    spawn_blocking(move || {
        let workspace = app.state::<Workspace>();
        let _guard = workspace.claim()?;
        workspace.cancelled.store(false, Ordering::Relaxed);
        task(&workspace)
    })
    .await?
}

fn backup_path(app: &AppHandle) -> CommandResult<PathBuf> {
    Ok(app.path().app_local_data_dir()?.join("last-scan.recovery"))
}

fn refuse_scanned_drive(scanned: Option<char>, folder: &Path) -> CommandResult<()> {
    if is_on_drive(folder, scanned)? {
        return Err(CommandError::new(ErrorCode::SameDrive, &folder.display()));
    }
    Ok(())
}

/// Forwards a growing number to the interface, a few times a second.
fn every_interval(workspace: &Workspace, channel: &Channel<u64>) -> impl FnMut(u64) {
    let mut sent = Instant::now();
    move |value| {
        if sent.elapsed() >= UPDATE_INTERVAL {
            sent = Instant::now();
            // A closed window no longer listens; its task is cancelled with it.
            if channel.send(value).is_err() {
                workspace.cancelled.store(true, Ordering::Relaxed);
            }
        }
    }
}

fn recover(
    workspace: &Workspace,
    ids: &[usize],
    destination: &Path,
    keys: &Path,
    copied: &Channel<u64>,
) -> CommandResult<RecoverySummary> {
    let session = workspace.session.read()?;
    let Session { source, case, .. } = session.as_ref().ok_or_else(nothing_scanned)?;
    refuse_scanned_drive(case.drive(), destination)?;
    let files: Vec<_> = ids.iter().filter_map(|id| case.files.get(*id)).cloned().collect();
    let input = Cancellable { input: &**source, cancelled: &workspace.cancelled };
    let mut send = every_interval(workspace, copied);
    let mut total = 0;
    let report = recovery_core::recover(&input, &files, destination, &mut |length| {
        total += length;
        send(total);
    });
    conclude(workspace, case, report, destination, keys)
}

fn repair(
    workspace: &Workspace,
    id: usize,
    reference: &Path,
    destination: &Path,
    keys: &Path,
    searched: &Channel<u64>,
) -> CommandResult<RecoverySummary> {
    let session = workspace.session.read()?;
    let Session { source, case, .. } = session.as_ref().ok_or_else(nothing_scanned)?;
    refuse_scanned_drive(case.drive(), destination)?;
    let file = case.files.get(id).ok_or_else(nothing_scanned)?;
    let input = Cancellable { input: &**source, cancelled: &workspace.cancelled };
    let reference = Source::open_image(reference)?;
    let mut send = every_interval(workspace, searched);
    let rebuilt = repair_video(&input, file, &reference, destination, &mut send)?;
    let report = Report { recovered: vec![rebuilt], ..Report::default() };
    conclude(workspace, case, report, destination, keys)
}

/// Signs what was recovered and keeps it for the previews of the interface.
fn conclude(
    workspace: &Workspace,
    case: &Case,
    mut report: Report,
    destination: &Path,
    keys: &Path,
) -> CommandResult<RecoverySummary> {
    if !report.recovered.is_empty() {
        let written = evidence::signing_key(keys, case.drive())
            .and_then(|key| evidence::write(destination, case, &report, &key));
        if let Err(error) = written {
            let name = "Signed evidence".to_owned();
            report.failures.push(Failure { name, reason: error.to_string() });
        }
    }
    let mut recovered = workspace.recovered.lock()?;
    let ids = recovered.len()..;
    let views = ids.zip(&report.recovered).map(|(id, file)| RecoveredView::new(id, file)).collect();
    recovered.extend(report.recovered);
    Ok(RecoverySummary {
        files: views,
        failures: report.failures,
        interruption: report.interruption.map(CommandError::from),
    })
}

fn nothing_scanned() -> CommandError {
    CommandError::new(ErrorCode::Other, &"nothing was scanned")
}
