use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, ErrorKind};
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::allocation::{Allocation, Overlap};
use crate::bytes::index;
use crate::content::{Content, ContentReader, Extent};
use crate::formats::{Family, Format, HEAD_LENGTH, Kind, Measured, Metadata, Verdict};
use crate::numbering::{Gap, find_gaps};
use crate::source::{ReadAt, Tail};
use crate::{exfat, fat32, ntfs, thumbnails};

/// Files start on a sector boundary whatever the filesystem was.
const SECTOR: usize = 512;
const CHUNK_LENGTH: u64 = 4 * 1024 * 1024;
/// Shorter broken files are noise, not something worth watching.
/// Room for a cut recording, whose real end is unknown.
const MAX_OPEN_LENGTH: u64 = 4 * 1024 * 1024 * 1024;
const MIN_PARTIAL_LENGTH: u64 = 8 * 1024;

/// Reports (done, total); an error stops the scan.
pub type Progress<'a> = &'a mut dyn FnMut(u64, u64) -> io::Result<()>;

/// A media file named by the filesystem, not yet checked.
pub struct Candidate {
    pub name: String,
    pub folder: String,
    pub format: &'static Format,
    pub size: u64,
    pub modified: Option<i64>,
    /// `modified` is the time a clock showed, in an unknown time zone.
    pub modified_is_local: bool,
    pub content: Content,
}

pub struct Volume {
    pub allocation: Allocation,
    /// Deleted files.
    pub candidates: Vec<Candidate>,
    pub live: Vec<Candidate>,
    /// Deleted media left out because it is compressed or encrypted.
    pub skipped: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Depth {
    /// Only the files the filesystem still lists: minutes at most.
    Quick,
    /// Also reads all free space, which takes as long as the disk needs.
    Deep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Condition {
    /// Nothing suggests damage.
    Good,
    /// Some of the content is missing or belongs to another file.
    Partial,
    /// The content is gone; only the name remains.
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Flaw {
    /// A live file now uses the start of this one.
    Overwritten,
    /// A live file now uses a later part of this one.
    PartlyOverwritten,
    /// Its place on the disk is blank.
    Erased,
    /// Its place on the disk holds something else.
    Replaced,
    /// The content may be another file's.
    Doubtful,
    /// The end is missing.
    Incomplete,
    /// Put together from two places of the disk that fit each other.
    Reassembled,
    /// Neither recognised nor blank: the content may be another file's.
    Unrecognized,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Filesystem,
    Signature,
    /// Still present in an earlier state of the drive.
    Snapshot,
    /// A small picture kept by Windows.
    Thumbnail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// Reading the filesystem's own list of files.
    Index,
    /// Checking the content of the files it named.
    Check,
    /// Searching free space for file signatures.
    Search,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundFile {
    pub name: String,
    pub folder: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: Option<i64>,
    /// `modified` is the time a clock showed, in an unknown time zone.
    #[serde(default)]
    pub modified_is_local: bool,
    pub metadata: Metadata,
    pub condition: Condition,
    /// Why the condition is not good, or cannot be trusted.
    pub flaw: Option<Flaw>,
    /// Set once the whole content was read.
    pub verdict: Option<Verdict>,
    pub origin: Origin,
    #[serde(skip)]
    pub mime: &'static str,
    #[serde(skip)]
    pub content: Content,
}

impl FoundFile {
    /// A file proven damaged no longer counts as good.
    pub fn set_verdict(&mut self, verdict: Verdict) {
        self.verdict = Some(verdict);
        if self.condition == Condition::Good && matches!(verdict, Verdict::Damaged { .. }) {
            self.condition = Condition::Partial;
        }
    }
}

pub enum ScanEvent {
    /// Number of deleted media left out because they cannot be read, sent once the
    /// filesystem is read.
    Skipped(u64),
    /// Every byte range no live file uses, sent once the filesystem is read.
    Free(Vec<Range<u64>>),
    /// Numbers missing from the names of the drive, deleted files included.
    Gaps(Vec<Gap>),
    /// A range just searched for signatures.
    Searched(Range<u64>),
    Progress {
        stage: Stage,
        done: u64,
        total: u64,
    },
    Found(FoundFile),
}

type Sink<'a> = &'a mut dyn FnMut(ScanEvent);

/// Lists deleted media, first from the filesystem, then from free space.
/// Without a readable filesystem, even a quick scan has to search everything.
///
/// # Errors
/// Fails when the source stops being readable, or with `Interrupted` on cancellation.
pub fn scan(input: &dyn ReadAt, depth: Depth, sink: Sink) -> io::Result<()> {
    if let Some(files) = thumbnails::read(input)? {
        for file in files {
            sink(ScanEvent::Found(file));
        }
        return Ok(());
    }
    let Some(Volume { allocation, candidates, live, skipped }) = read_volume(input, sink)? else {
        let everything = 0..input.size();
        sink(ScanEvent::Free(vec![everything.clone()]));
        search(input, &[everything], None, &BTreeMap::new(), 0, sink)?;
        return Ok(());
    };
    sink(ScanEvent::Skipped(skipped));
    let free = allocation.free_ranges();
    sink(ScanEvent::Free(free.clone()));
    let names = live.iter().chain(&candidates);
    let gaps = find_gaps(names.map(|file| (file.folder.as_str(), file.name.as_str())));
    sink(ScanEvent::Gaps(gaps));
    let recovered = check(input, candidates, &allocation, sink)?;
    if depth == Depth::Deep {
        search(input, &free, Some(&allocation), &recovered, 0, sink)?;
    }
    Ok(())
}

/// Continues the search of a deep scan from `position`, after the files `found`.
///
/// # Errors
/// As `scan`.
pub fn resume(
    input: &dyn ReadAt,
    position: u64,
    found: &[FoundFile],
    sink: Sink,
) -> io::Result<()> {
    let volume = read_volume(input, sink)?;
    if let Some(volume) = &volume {
        sink(ScanEvent::Skipped(volume.skipped));
    }
    let allocation = volume.map(|volume| volume.allocation);
    let everything = 0..input.size();
    let free = allocation.as_ref().map_or(vec![everything], Allocation::free_ranges);
    sink(ScanEvent::Free(free.clone()));
    let intact = found.iter().filter(|file| file.condition == Condition::Good);
    let recovered = intact.flat_map(|file| file.content.places(u64::MAX));
    let recovered = recovered.map(|place| (place.start, place.end)).collect();
    search(input, &free, allocation.as_ref(), &recovered, position, sink)
}

/// Lists media present in `snapshot`, an earlier state of a drive, and gone from
/// `current` or changed since. A file only renamed or moved is still there.
///
/// # Errors
/// As `scan`, and with `InvalidData` when either has no readable filesystem.
pub fn compare(snapshot: &dyn ReadAt, current: &dyn ReadAt, sink: Sink) -> io::Result<()> {
    let unreadable = || io::Error::new(ErrorKind::InvalidData, "the filesystem cannot be read");
    let earlier = read_volume(snapshot, sink)?.ok_or_else(unreadable)?;
    let present = read_volume(current, sink)?.ok_or_else(unreadable)?.live;
    sink(ScanEvent::Free(earlier.allocation.free_ranges()));
    let contents: HashSet<_> = present.iter().map(|file| (file.size, file.modified)).collect();
    let is_missing =
        |file: &Candidate| file.size > 0 && !contents.contains(&(file.size, file.modified));
    let mut missing: Vec<Candidate> = earlier.live.into_iter().filter(is_missing).collect();
    missing.sort_by_key(|file| file.content.first_offset());
    let total = missing.len() as u64;
    for (done, file) in (1..).zip(missing) {
        let is_damaged = ContentReader::new(snapshot, &file.content, file.size).is_damaged()?;
        let condition = partial_or_good(false, is_damaged || file.content.length() < file.size);
        sink(ScanEvent::Found(named_file(snapshot, file, condition, Origin::Snapshot)?));
        sink(ScanEvent::Progress { stage: Stage::Check, done, total });
    }
    Ok(())
}

fn named_file(
    input: &dyn ReadAt,
    file: Candidate,
    (condition, flaw): (Condition, Option<Flaw>),
    origin: Origin,
) -> io::Result<FoundFile> {
    let family = file.format.family.filter(|_| condition != Condition::Lost);
    let metadata = match family {
        Some(family) => family.metadata(&ContentReader::new(input, &file.content, file.size))?,
        None => Metadata::default(),
    };
    Ok(FoundFile {
        name: file.name,
        folder: file.folder,
        kind: file.format.kind,
        size: file.size,
        modified: file.modified,
        modified_is_local: file.modified_is_local,
        metadata,
        condition,
        flaw,
        verdict: None,
        origin,
        mime: file.format.mime,
        content: file.content,
    })
}

fn read_volume(input: &dyn ReadAt, sink: Sink) -> io::Result<Option<Volume>> {
    let mut progress = |done, total| {
        sink(ScanEvent::Progress { stage: Stage::Index, done, total });
        Ok(())
    };
    for read in [ntfs::read, exfat::read, fat32::read] {
        if let Some(volume) = read(input, &mut progress)? {
            return Ok(Some(volume));
        }
    }
    Ok(None)
}

/// Reports the candidates and returns the byte ranges of the intact ones.
fn check(
    input: &dyn ReadAt,
    mut candidates: Vec<Candidate>,
    allocation: &Allocation,
    sink: Sink,
) -> io::Result<BTreeMap<u64, u64>> {
    // Disk order spares hard drives most of the seeking.
    candidates.sort_by_key(|candidate| candidate.content.first_offset());
    let total = candidates.len() as u64;
    let shared = find_shared(&candidates);
    let mut recovered = BTreeMap::new();
    for ((done, candidate), is_shared) in (1..).zip(candidates).zip(shared) {
        if let Some((condition, flaw)) = judge(input, &candidate, allocation, is_shared)? {
            // A doubtful file is left to the search too, which may name its real content.
            if condition == Condition::Good {
                let places = candidate.content.places(u64::MAX);
                recovered.extend(places.iter().map(|place| (place.start, place.end)));
            }
            let file = named_file(input, candidate, (condition, flaw), Origin::Filesystem)?;
            sink(ScanEvent::Found(file));
        }
        sink(ScanEvent::Progress { stage: Stage::Check, done, total });
    }
    Ok(recovered)
}

/// Tells which candidates have content in places another one claims as well. The same
/// file listed twice, as a move leaves it on exFAT and FAT32, does not contradict itself.
fn find_shared(candidates: &[Candidate]) -> Vec<bool> {
    let mut files = HashMap::new();
    let mut owners = Vec::new();
    let mut claims = Vec::new();
    for (number, file) in candidates.iter().enumerate() {
        let places = file.content.places(file.size);
        let owner = *files.entry((places.clone(), file.size, file.modified)).or_insert(number);
        if owner == number {
            claims.extend(places.iter().map(|place| (place.start, place.end, number)));
        }
        owners.push(owner);
    }
    claims.sort_unstable();
    let mut shared = HashSet::new();
    // The claim reaching the furthest is the only one a later claim must be compared to.
    let (mut furthest, mut holder) = (0, 0);
    for (start, end, owner) in claims {
        if start < furthest {
            shared.extend([owner, holder]);
        }
        if end > furthest {
            (furthest, holder) = (end, owner);
        }
    }
    owners.iter().map(|owner| shared.contains(owner)).collect()
}

/// `None` when there is nothing to show.
fn judge(
    input: &dyn ReadAt,
    candidate: &Candidate,
    allocation: &Allocation,
    is_shared: bool,
) -> io::Result<Option<(Condition, Option<Flaw>)>> {
    if candidate.size == 0 {
        return Ok(None);
    }
    // `.ts` is also TypeScript: only the video signature makes it a video.
    let is_ambiguous = candidate.format.family == Some(Family::TransportStream);
    let overlap = match &candidate.content {
        Content::Resident(_) => Overlap::None,
        Content::Extents(extents) | Content::Compressed { extents, .. } => {
            allocation.overlap(extents)
        }
    };
    // Most deleted files end here, without a slow seek to read their content.
    if overlap == Overlap::Start {
        return Ok((!is_ambiguous).then_some((Condition::Lost, Some(Flaw::Overwritten))));
    }
    let reader = ContentReader::new(input, &candidate.content, candidate.size);
    let mut head = [0; HEAD_LENGTH];
    reader.read_at(0, &mut head)?;
    let family = Family::detect(&head);
    if family.is_none() && is_ambiguous {
        return Ok(None);
    }
    let is_blank = head.iter().all(|byte| *byte == 0);
    if family.is_none() && (candidate.format.family.is_some() || is_blank) {
        let flaw = if is_blank { Flaw::Erased } else { Flaw::Replaced };
        return Ok(Some((Condition::Lost, Some(flaw))));
    }
    let is_foreign = candidate.format.family.is_some_and(|expected| family != Some(expected));
    if overlap == Overlap::None && (is_shared || is_foreign) {
        return Ok(Some((Condition::Partial, Some(Flaw::Doubtful))));
    }
    let is_broken = match family.filter(|family| family.is_quick_to_measure()) {
        Some(family) => family.measure(&reader)?.is_some_and(|measured| !measured.complete),
        None => false,
    };
    let is_short = candidate.content.length() < candidate.size || reader.is_damaged()?;
    let verdict = partial_or_good(overlap == Overlap::Some, is_broken || is_short);
    let is_unknown = family.is_none() && verdict.0 == Condition::Good;
    Ok(Some(if is_unknown { (Condition::Good, Some(Flaw::Unrecognized)) } else { verdict }))
}

fn partial_or_good(is_overwritten: bool, is_incomplete: bool) -> (Condition, Option<Flaw>) {
    if is_overwritten {
        (Condition::Partial, Some(Flaw::PartlyOverwritten))
    } else if is_incomplete {
        (Condition::Partial, Some(Flaw::Incomplete))
    } else {
        (Condition::Good, None)
    }
}

/// Finds files by signature in `ranges` from `position` on, skipping those
/// already `recovered`.
fn search(
    input: &dyn ReadAt,
    ranges: &[Range<u64>],
    allocation: Option<&Allocation>,
    recovered: &BTreeMap<u64, u64>,
    position: u64,
    sink: Sink,
) -> io::Result<()> {
    let total = ranges.iter().map(|range| range.end - range.start).sum();
    let mut done = 0;
    // Start of the first byte not covered by a file already found.
    let mut resume = 0;
    let mut buffer = Vec::new();
    for range in ranges {
        let mut start = position.clamp(range.start, range.end);
        if start > range.start {
            sink(ScanEvent::Searched(range.start..start));
            done += start - range.start;
        }
        while start < range.end {
            let length = CHUNK_LENGTH.min(range.end - start);
            if start + length > resume {
                buffer.resize(index(length) + HEAD_LENGTH, 0);
                input.read_at(start, &mut buffer)?;
                for at in (0..index(length)).step_by(SECTOR) {
                    let offset = start + at as u64;
                    let head = &buffer[at..at + HEAD_LENGTH];
                    if offset < resume {
                        continue;
                    }
                    let Some(family) = Family::detect(head) else { continue };
                    if let Some(end) = end_of_recovered(recovered, offset) {
                        resume = end;
                    } else if let Some(file) = carve(input, family, offset..range.end, allocation)?
                    {
                        if file.condition == Condition::Good {
                            resume = offset + file.size;
                        }
                        sink(ScanEvent::Found(file));
                    }
                }
            }
            sink(ScanEvent::Searched(start..start + length));
            start += length;
            done += length;
            sink(ScanEvent::Progress { stage: Stage::Search, done, total });
        }
    }
    Ok(())
}

fn end_of_recovered(recovered: &BTreeMap<u64, u64>, offset: u64) -> Option<u64> {
    let (_, end) = recovered.range(..=offset).next_back()?;
    (offset < *end).then_some(*end)
}

/// Reads the file at the start of `place`, which ends with the free space.
fn carve(
    input: &dyn ReadAt,
    family: Family,
    place: Range<u64>,
    allocation: Option<&Allocation>,
) -> io::Result<Option<FoundFile>> {
    let offset = place.start;
    let tail = Tail { input, start: offset };
    let Some(measured) = family.measure(&tail)? else {
        return Ok(None);
    };
    let Measured { extension, mut length, mut complete, is_open_ended } = measured;
    // The input is a whole disk here, not a file: its end means nothing.
    if is_open_ended {
        complete = false;
        length = length.min(place.end - offset).min(MAX_OPEN_LENGTH);
    }
    let Some(format) = Format::from_extension(extension) else {
        return Ok(None);
    };
    if !complete && length < MIN_PARTIAL_LENGTH {
        return Ok(None);
    }
    let extents = vec![Extent { offset: Some(offset), length }];
    let overlap = allocation.map_or(Overlap::None, |allocation| allocation.overlap(&extents));
    let (condition, flaw) = partial_or_good(overlap != Overlap::None, !complete);
    let prefix = match format.kind {
        Kind::Image => "photo",
        Kind::Video => "video",
    };
    let metadata = family.metadata(&tail)?;
    // The date sorts nameless files, even outside this application.
    let date = metadata.taken.as_ref().map(|taken| format!("{} ", taken.replace(':', ".")));
    let date = date.unwrap_or_default();
    Ok(Some(FoundFile {
        name: format!("{date}{prefix}_{}.{extension}", offset / SECTOR as u64),
        folder: String::new(),
        kind: format.kind,
        size: length,
        modified: None,
        modified_is_local: false,
        metadata,
        condition,
        flaw,
        verdict: None,
        origin: Origin::Signature,
        mime: format.mime,
        content: Content::Extents(extents),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    use crate::source::Source;

    fn candidate(name: &str, places: &[(u64, u64)]) -> io::Result<Candidate> {
        let extent =
            |(start, end): &(u64, u64)| Extent { offset: Some(*start), length: end - start };
        let content = Content::Extents(places.iter().map(extent).collect());
        Ok(Candidate {
            name: name.to_owned(),
            folder: String::new(),
            format: Format::from_name(name).ok_or(ErrorKind::InvalidInput)?,
            size: content.length(),
            modified: None,
            modified_is_local: false,
            content,
        })
    }

    #[test]
    fn every_file_sharing_a_place_is_told() -> io::Result<()> {
        let files = [
            candidate("around.jpg", &[(0, 100)])?,
            candidate("inside.jpg", &[(10, 20)])?,
            candidate("fragment.jpg", &[(500, 510), (90, 95)])?,
            candidate("next.jpg", &[(100, 200)])?,
            candidate("alone.jpg", &[(600, 700)])?,
        ];
        assert_eq!(find_shared(&files), [true, true, true, false, false]);
        Ok(())
    }

    #[test]
    fn a_file_listed_twice_does_not_contradict_itself() -> io::Result<()> {
        let mut files =
            vec![candidate("a.jpg", &[(0, 100)])?, candidate("$RABCDEF.jpg", &[(0, 100)])?];
        assert_eq!(find_shared(&files), [false, false]);
        files.push(candidate("b.jpg", &[(50, 60)])?);
        assert_eq!(find_shared(&files), [true, true, true]);
        Ok(())
    }

    #[test]
    fn content_of_another_family_is_doubtful() -> io::Result<()> {
        let media = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/media");
        let doubtful = (Condition::Partial, Some(Flaw::Doubtful));
        let good = (Condition::Good, None);
        let cases = [
            ("a.jpg", "a.jpg", false, good),
            ("a.jpg", "a.jpg", true, doubtful),
            ("a.jpg", "a.mp4", false, doubtful),
            ("b.png", "b.jpg", false, doubtful),
            // Same container.
            ("h.mov", "h.mp4", false, good),
            ("o.avif", "o.heic", false, good),
            ("f.tiff", "f.nef", false, good),
            ("n.mts", "n.mpg", false, doubtful),
        ];
        for (content, name, is_shared, expected) in cases {
            let source = Source::open_image(&media.join(content))?;
            let size = fs::metadata(media.join(content))?.len();
            let free = Allocation {
                bitmap: vec![0; index(size)],
                cluster_size: 512,
                start: 0,
                cluster_count: size,
            };
            let file = candidate(name, &[(0, size)])?;
            assert_eq!(judge(&source, &file, &free, is_shared)?, Some(expected), "{name}");
            let used = Allocation { bitmap: vec![0b10; index(size)], ..free };
            let overwritten = (Condition::Partial, Some(Flaw::PartlyOverwritten));
            assert_eq!(judge(&source, &file, &used, is_shared)?, Some(overwritten), "{name}");
        }
        Ok(())
    }
}
