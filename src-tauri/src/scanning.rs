use std::io;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use recovery_core::{
    Cancellable, Depth, ScanEvent, Source, Stage, compare, fingerprint, resume, scan,
};
use tauri::ipc::Channel;

use crate::case::{Case, Subject, Target};
use crate::error::{CommandError, CommandResult, ErrorCode};
use crate::location::is_on_drive;
use crate::session::{Session, Workspace};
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
    let mut case = Case::new(subject, &source, depth)?;
    case.image_of = imaged_drive(workspace, &case);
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
        backup: is_elsewhere(&backup, case.drive()).then_some(backup),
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
            ScanEvent::Skipped(count) => self.case.skipped = count,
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
        if !self.case.is_worth_keeping() {
            return;
        }
        if self.backup.as_ref().is_some_and(|path| self.case.save(path).is_err()) {
            self.backup = None;
        }
    }
}

/// Whether writing to `path` leaves the scanned drive alone.
fn is_elsewhere(path: &std::path::Path, scanned: Option<char>) -> bool {
    path.parent().is_some_and(|folder| is_on_drive(folder, scanned).is_ok_and(|is_on| !is_on))
}

/// The connected drive an image was made from, whatever program made it.
pub fn imaged_drive(workspace: &Workspace, case: &Case) -> Option<char> {
    if !matches!(case.subject.target, Target::Image { .. }) {
        return None;
    }
    let drives = workspace.drives.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let letters = drives.iter().map(|drive| drive.letter);
    same_volume(case, letters, |letter| open(workspace, &Target::Drive { letter }))
}

/// A drive that cannot be read cannot be told apart: it is left out.
fn same_volume(
    case: &Case,
    mut letters: impl Iterator<Item = char>,
    open: impl Fn(char) -> io::Result<Source>,
) -> Option<char> {
    letters.find(|letter| {
        open(*letter).and_then(|drive| fingerprint(&drive)).is_ok_and(|own| own == case.fingerprint)
    })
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn scan_ntfs(workspace: &Workspace, depth: Depth, backup: &Path) -> CommandResult<()> {
        let subject = Subject { target: ntfs_image(), name: String::new(), details: String::new() };
        start(workspace, subject, depth, backup.to_owned(), &Channel::new(|_| Ok(())))
    }

    fn ntfs_image() -> Target {
        let path = "../crates/core/tests/fixtures/ntfs.img";
        Target::Image { path: Path::new(env!("CARGO_MANIFEST_DIR")).join(path) }
    }

    #[test]
    fn an_image_protects_the_drive_it_was_made_from() -> Result<(), Box<dyn std::error::Error>> {
        let folder = tempfile::tempdir()?;
        let backup = folder.path().join("last-scan.recovery");
        let letter = folder.path().to_string_lossy().chars().next().ok_or("no letter")?;
        let workspace = Workspace::default();
        let Target::Image { path } = ntfs_image() else { return Err("no image".into()) };
        scan_ntfs(&workspace, Depth::Deep, &backup).map_err(|error| error.detail)?;
        let session = workspace.session.read().map_err(|error| error.to_string())?;
        let case = &session.as_ref().ok_or("no session")?.case;
        let open = |drive| match drive {
            'X' => Err(io::Error::other("unreadable")),
            'Y' => Source::open_image(&path.with_file_name("exfat.img")),
            _ => Source::open_image(&path),
        };

        assert_eq!(same_volume(case, ['X', 'Y', letter].into_iter(), open), Some(letter));
        assert_eq!(same_volume(case, ['X', 'Y'].into_iter(), open), None);
        Ok(())
    }

    #[test]
    fn a_quick_scan_leaves_the_saved_deep_scan_alone() -> Result<(), Box<dyn std::error::Error>> {
        let folder = tempfile::tempdir()?;
        let backup = folder.path().join("last-scan.recovery");
        let scan = |depth| scan_ntfs(&Workspace::default(), depth, &backup);

        assert!(scan(Depth::Deep).is_ok());
        assert_eq!(Case::load(&backup)?.depth, Depth::Deep);
        assert!(scan(Depth::Quick).is_ok());
        assert_eq!(Case::load(&backup)?.depth, Depth::Deep);
        Ok(())
    }
}
