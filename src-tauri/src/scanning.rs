use std::io;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use recovery_core::{Cancellable, Depth, ScanEvent, Source, Stage, compare, resume, scan};
use tauri::ipc::Channel;

use crate::case::{Case, Subject, Target};
use crate::error::{CommandError, CommandResult, ErrorCode};
use crate::session::{Session, Workspace, drive_of};
use crate::stats::Stats;
use crate::views::{Figures, ScanUpdate};

pub const UPDATE_INTERVAL: Duration = Duration::from_millis(100);
const SAVE_INTERVAL: Duration = Duration::from_mins(1);

/// Keeps the figures of a scan and sends them to the interface.
struct Recorder<'a> {
    case: &'a mut Case,
    update: ScanUpdate,
    updates: &'a Channel<ScanUpdate>,
    workspace: &'a Workspace,
    /// Where the scan is saved as it goes, if anywhere.
    backup: Option<PathBuf>,
    sent: Instant,
    saved: Instant,
}

pub fn start(
    workspace: &Workspace,
    subject: Subject,
    depth: Depth,
    backup: PathBuf,
    updates: &Channel<ScanUpdate>,
) -> CommandResult<()> {
    *workspace.session.write()? = None;
    let source = open(workspace, &subject.target)?;
    let case = Case::new(subject, &source, depth)?;
    run(workspace, Arc::new(source), case, backup, updates)
}

pub fn go_on(
    workspace: &Workspace,
    backup: PathBuf,
    updates: &Channel<ScanUpdate>,
) -> CommandResult<()> {
    let Some(mut session) = workspace.session.write()?.take() else {
        return Err(CommandError::new(ErrorCode::Other, &"nothing was scanned"));
    };
    session.case.rewind();
    run(workspace, session.source, session.case, backup, updates)
}

fn run(
    workspace: &Workspace,
    source: Arc<Source>,
    mut case: Case,
    backup: PathBuf,
    updates: &Channel<ScanUpdate>,
) -> CommandResult<()> {
    let figures = Figures { stats: Stats::default(), ..Figures::new(&case) };
    let now = Instant::now();
    let mut recorder = Recorder {
        update: ScanUpdate { stage: Stage::Index, done: 0, total: 0, figures },
        backup: is_elsewhere(&backup, case.subject.drive()).then_some(backup),
        case: &mut case,
        updates,
        workspace,
        sent: now,
        saved: now,
    };
    let result = recorder.scan(&source);
    recorder.finish(result.is_ok());
    let id = workspace.last_session.fetch_add(1, Ordering::Relaxed) + 1;
    *workspace.session.write()? = Some(Session { id, source, case });
    Ok(result?)
}

impl Recorder<'_> {
    fn scan(&mut self, source: &Source) -> io::Result<()> {
        let cancelled = &self.workspace.cancelled;
        let input = Cancellable { input: source, cancelled };
        let found = self.case.files.clone();
        for file in &found {
            self.update.figures.stats.add(file);
        }
        if let Target::Snapshot { letter, .. } = self.case.subject.target {
            let current = open(self.workspace, &Target::Drive { letter })?;
            let current = Cancellable { input: &current, cancelled };
            return compare(&input, &current, &mut |event| self.record(event));
        }
        match self.case.position {
            Some(position) => resume(&input, position, &found, &mut |event| self.record(event)),
            None => scan(&input, self.case.depth, &mut |event| self.record(event)),
        }
    }

    fn record(&mut self, event: ScanEvent) {
        match event {
            ScanEvent::Free(ranges) => self.case.map.set_free(&ranges),
            ScanEvent::Gaps(gaps) => self.case.gaps = gaps,
            ScanEvent::Searched(range) => {
                self.case.map.add_searched(&range);
                self.case.position = self.case.position.max(Some(range.end));
            }
            ScanEvent::Found(file) => {
                self.update.figures.stats.add(&file);
                self.case.map.add_file(&file);
                self.case.files.push(file);
            }
            ScanEvent::Progress { stage, done, total } => {
                (self.update.stage, self.update.done, self.update.total) = (stage, done, total);
            }
        }
        if self.sent.elapsed() >= UPDATE_INTERVAL {
            self.send();
            self.sent = Instant::now();
        }
        if self.saved.elapsed() >= SAVE_INTERVAL {
            self.save();
            self.saved = Instant::now();
        }
    }

    fn finish(&mut self, is_finished: bool) {
        self.case.is_finished = is_finished;
        self.send();
        self.save();
    }

    fn send(&mut self) {
        self.update.figures.cells = self.case.map.states();
        // A closed window no longer listens; the scan is cancelled with it.
        if self.updates.send(self.update.clone()).is_err() {
            self.workspace.cancelled.store(true, Ordering::Relaxed);
        }
    }

    /// Losing the backup is no reason to lose the scan: it is not tried again.
    fn save(&mut self) {
        if self.backup.as_ref().is_some_and(|path| self.case.save(path).is_err()) {
            self.backup = None;
        }
    }
}

/// Whether writing to `path` leaves the scanned drive alone.
fn is_elsewhere(path: &std::path::Path, scanned: Option<char>) -> bool {
    let folder = path.parent().map(drive_of);
    scanned.is_none() || matches!(folder, Some(Ok(drive)) if drive != scanned)
}

pub fn open(workspace: &Workspace, target: &Target) -> io::Result<Source> {
    let letter = match target {
        Target::Image { path } => return Source::open_image(path),
        Target::Drive { letter } | Target::Snapshot { letter, .. } => *letter,
    };
    let drives = workspace.drives.lock().unwrap_or_else(PoisonError::into_inner);
    let drive = drives.iter().find(|drive| drive.letter == letter);
    let size = drive.ok_or_else(|| io::Error::other(format!("no drive {letter}:")))?.size;
    match target {
        Target::Snapshot { number, .. } => Source::open_snapshot(*number, size),
        _ => Source::open_drive(letter, size),
    }
}
