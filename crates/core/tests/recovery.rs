//! End-to-end checks on images made by the real filesystem tools (`mkntfs`,
//! `mkfs.vfat`, `mkfs.exfat`) and mounted by Linux to write, then delete, files.

use std::error::Error;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::UNIX_EPOCH;

use recovery_core::{
    Cancellable, Condition, Content, ContentReader, CopyKind, Depth, Extent, FoundFile, Origin,
    ReadAt, ScanEvent, Source, Verdict, compare, create_image, diagnose, digest, recover,
    repair_video, resume, save_report, scan, verify,
};

type TestResult = Result<(), Box<dyn Error>>;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn scan_image(source: &Source) -> std::io::Result<Vec<FoundFile>> {
    scan_with(source, Depth::Deep)
}

fn scan_with(source: &Source, depth: Depth) -> std::io::Result<Vec<FoundFile>> {
    let mut files = Vec::new();
    scan(source, depth, &mut |event| {
        if let ScanEvent::Found(file) = event {
            files.push(file);
        }
    })?;
    Ok(files)
}

fn content(source: &Source, file: &FoundFile) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut bytes = vec![0; usize::try_from(file.size)?];
    ContentReader::new(source, &file.content, file.size).read_at(0, &mut bytes)?;
    Ok(bytes)
}

fn assert_deleted_files_are_found(image: &str) -> TestResult {
    let source = Source::open_image(&fixture(image))?;
    let mut files = scan_image(&source)?;
    files.sort_by(|left, right| left.name.cmp(&right.name));

    let summary: Vec<_> = files
        .iter()
        .map(|file| (file.name.as_str(), file.folder.as_str(), file.condition, file.origin))
        .collect();
    let expected = [
        ("clip.mp4", "Photos", Condition::Good, Origin::Filesystem),
        (
            "plage au coucher du soleil.jpg",
            r"Photos\Vacances été",
            Condition::Good,
            Origin::Filesystem,
        ),
    ];
    assert_eq!(summary, expected);
    assert_eq!(content(&source, &files[0])?, fs::read(fixture("media/g.mp4"))?);
    assert_eq!(content(&source, &files[1])?, fs::read(fixture("media/a.jpg"))?);
    Ok(())
}

#[test]
fn ntfs_deleted_files_keep_name_folder_and_content() -> TestResult {
    assert_deleted_files_are_found("ntfs.img")
}

#[test]
fn exfat_deleted_files_keep_name_folder_and_content() -> TestResult {
    assert_deleted_files_are_found("exfat.img")
}

#[test]
fn fat32_deleted_files_keep_name_folder_and_content() -> TestResult {
    assert_deleted_files_are_found("fat32.img")
}

#[test]
fn every_format_is_found_by_signature_without_a_filesystem() -> TestResult {
    let source = Source::open_image(&fixture("raw.img"))?;
    let files = scan_image(&source)?;

    let mut paths: Vec<_> = fs::read_dir(fixture("media"))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    paths.sort();
    let mut extensions = Vec::new();
    for (path, file) in paths.iter().zip(&files) {
        assert!(content(&source, file)? == fs::read(path)?, "{} differs", path.display());
        assert_eq!(file.condition, Condition::Good, "{}", path.display());
        extensions.push(file.name.rsplit('.').next().unwrap_or_default());
    }
    let expected = [
        "jpg", "png", "gif", "webp", "bmp", "tif", "mp4", "mov", "mkv", "webm", "avi", "ts", "wmv",
        "mts", "avif",
    ];
    assert_eq!(extensions, expected);
    assert_eq!(files.len(), paths.len());
    Ok(())
}

#[test]
fn a_formatted_volume_still_yields_its_media() -> TestResult {
    let mut image = fs::read(fixture("ntfs.img"))?;
    image[..512].fill(0);
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("formatted.img");
    fs::write(&path, image)?;

    let source = Source::open_image(&path)?;
    let files = scan_image(&source)?;
    let clip = fs::read(fixture("media/g.mp4"))?;
    let mut matches = 0;
    for file in &files {
        matches += usize::from(content(&source, file)? == clip);
    }
    assert_eq!(matches, 1);
    Ok(())
}

#[test]
fn wiped_content_is_reported_as_lost() -> TestResult {
    let mut image = fs::read(fixture("ntfs.img"))?;
    let clip = fs::read(fixture("media/g.mp4"))?;
    let start = image
        .windows(64)
        .position(|window| window == &clip[..64])
        .ok_or("the clip should be in the image")?;
    image[start..start + clip.len()].fill(0);
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("trimmed.img");
    fs::write(&path, image)?;

    let files = scan_image(&Source::open_image(&path)?)?;
    let clip = files.iter().find(|file| file.name == "clip.mp4").ok_or("clip.mp4 not listed")?;
    assert_eq!(clip.condition, Condition::Lost);
    Ok(())
}

#[test]
fn corrupt_metadata_never_panics() -> TestResult {
    let folder = tempfile::tempdir()?;
    for name in ["ntfs.img", "exfat.img", "fat32.img"] {
        let original = fs::read(fixture(name))?;
        // Fixed-seed generator, so that a failure can be replayed.
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        for round in 0..20 {
            let mut image = original.clone();
            for _ in 0..4000 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let position = usize::try_from(state >> 8)? % image.len();
                // Keep the signature, or nothing past it would be exercised.
                if position > 128 {
                    image[position] = state.to_le_bytes()[0];
                }
            }
            let path = folder.path().join(format!("{round}-{name}"));
            fs::write(&path, image)?;
            scan_image(&Source::open_image(&path)?)?;
        }
    }
    Ok(())
}

#[test]
fn recover_writes_folders_and_dates_and_never_overwrites() -> TestResult {
    let source = Source::open_image(&fixture("ntfs.img"))?;
    let files = scan_image(&source)?;
    let destination = tempfile::tempdir()?;

    let first = recover(&source, &files, destination.path(), &mut |_| {});
    let second = recover(&source, &files, destination.path(), &mut |_| {});

    assert_eq!((first.recovered.len(), second.recovered.len()), (2, 2));
    let original = fs::read(fixture("media/g.mp4"))?;
    let modified = files.iter().find(|file| file.name == "clip.mp4").and_then(|file| file.modified);
    for name in ["clip.mp4", "clip (1).mp4"] {
        let path = destination.path().join("Photos").join(name);
        assert_eq!(fs::read(&path)?, original);
        let written = fs::metadata(&path)?.modified()?.duration_since(UNIX_EPOCH)?;
        assert_eq!(Some(i64::try_from(written.as_millis())?), modified);
    }
    Ok(())
}

#[test]
fn cancelling_a_recovery_leaves_no_partial_file() -> TestResult {
    let source = Source::open_image(&fixture("ntfs.img"))?;
    let files = scan_image(&source)?;
    let destination = tempfile::tempdir()?;
    let cancelled = AtomicBool::new(true);
    let input = Cancellable { input: &source, cancelled: &cancelled };

    let report = recover(&input, &files, destination.path(), &mut |_| {});

    let kind = report.interruption.map(|error| error.kind());
    assert_eq!(kind, Some(std::io::ErrorKind::Interrupted));
    assert!(report.recovered.is_empty());
    let folder = destination.path().join("Photos");
    let leftovers =
        fs::read_dir(folder)?.filter_map(Result::ok).filter(|entry| entry.path().is_file());
    assert_eq!(leftovers.count(), 0);
    Ok(())
}

#[test]
fn recovered_files_come_with_their_path_and_digest() -> TestResult {
    let source = Source::open_image(&fixture("ntfs.img"))?;
    let mut files = scan_image(&source)?;
    files.retain(|file| file.name == "clip.mp4");
    let destination = tempfile::tempdir()?;

    let report = recover(&source, &files, destination.path(), &mut |_| {});

    let [clip] = &report.recovered[..] else { panic!("one file should be recovered") };
    assert_eq!(clip.path, destination.path().join("Photos").join("clip.mp4"));
    // Computed from the original file with Python's hashlib.
    assert_eq!(clip.sha256, "338ee35e42f44c2dd339ef93dc70cd52c3c3476ac6c3cbfa95b8b033c80616a3");
    Ok(())
}

#[test]
fn reports_are_numbered_instead_of_overwritten() -> TestResult {
    let destination = tempfile::tempdir()?;
    let first = save_report(destination.path(), "one")?;
    let second = save_report(destination.path(), "two")?;
    assert_eq!(
        (fs::read_to_string(first)?, fs::read_to_string(second)?),
        ("one".into(), "two".into())
    );
    Ok(())
}

#[test]
fn a_quick_scan_skips_free_space_only_when_a_filesystem_is_readable() -> TestResult {
    let mut image = fs::read(fixture("ntfs.img"))?;
    let photo = fs::read(fixture("media/b.png"))?;
    // Orphan content past every file of the fixture, known to no index.
    let end = image.len() - 64 * 1024;
    image[end..end + photo.len()].copy_from_slice(&photo);
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("orphan.img");
    fs::write(&path, image)?;
    let source = Source::open_image(&path)?;

    assert_eq!(scan_with(&source, Depth::Quick)?.len(), 2);
    assert_eq!(scan_with(&source, Depth::Deep)?.len(), 3);
    let raw = Source::open_image(&fixture("raw.img"))?;
    assert_eq!(scan_with(&raw, Depth::Quick)?.len(), 15);
    Ok(())
}

/// A disk whose second half is damaged.
struct FailingDisk;

impl ReadAt for FailingDisk {
    fn size(&self) -> u64 {
        8192
    }

    fn read_at(&self, _: u64, buffer: &mut [u8]) -> std::io::Result<()> {
        buffer.fill(0);
        Ok(())
    }

    fn unreadable_in(&self, range: &Range<u64>) -> Vec<Range<u64>> {
        std::iter::once(range.start.max(4096)..range.end)
            .filter(|range| !range.is_empty())
            .collect()
    }
}

#[test]
fn unreadable_places_are_reported_for_the_file_they_belong_to() -> TestResult {
    let source = Source::open_image(&fixture("ntfs.img"))?;
    let mut healthy = scan_image(&source)?.swap_remove(0);
    healthy.size = 4096;
    healthy.content = Content::Extents(vec![Extent { offset: Some(0), length: 4096 }]);
    let mut holed = healthy.clone();
    holed.size = 8192;
    holed.content = Content::Extents(vec![Extent { offset: Some(0), length: 8192 }]);
    let input = Cancellable { input: &FailingDisk, cancelled: &AtomicBool::new(false) };
    let destination = tempfile::tempdir()?;

    let report = recover(&input, &[healthy, holed], destination.path(), &mut |_| {});

    let [healthy, holed] = &report.recovered[..] else { panic!("two files expected") };
    assert_eq!(healthy.unreadable.len(), 0);
    assert_eq!(holed.unreadable, std::iter::once(4096..8192).collect::<Vec<_>>());
    Ok(())
}

fn verdict_of(name: &str, damage: impl FnOnce(&mut Vec<u8>)) -> Result<Verdict, Box<dyn Error>> {
    let mut bytes = fs::read(fixture("media").join(name))?;
    damage(&mut bytes);
    let folder = tempfile::tempdir()?;
    let path = folder.path().join(name);
    fs::write(&path, bytes)?;
    let source = Source::open_image(&fixture("ntfs.img"))?;
    let mut file = scan_image(&source)?.swap_remove(0);
    name.clone_into(&mut file.name);
    Ok(verify(&Source::open_image(&path)?, &file)?)
}

#[test]
fn sound_files_are_verified_when_their_format_allows() -> TestResult {
    for name in ["a.jpg", "b.png"] {
        assert_eq!(verdict_of(name, |_| {})?, Verdict::Verified, "{name}");
    }
    for name in ["g.mp4", "h.mov"] {
        assert_eq!(verdict_of(name, |_| {})?, Verdict::Consistent, "{name}");
    }
    for name in ["c.gif", "d.webp", "e.bmp", "i.mkv", "k.avi", "o.avif"] {
        assert_eq!(verdict_of(name, |_| {})?, Verdict::Unchecked, "{name}");
    }
    Ok(())
}

#[test]
fn foreign_data_in_the_middle_is_noticed_where_it_starts() -> TestResult {
    let other = fs::read(fixture("media/i.mkv"))?;
    for name in ["a.jpg", "b.png", "g.mp4", "h.mov"] {
        let splice = |bytes: &mut Vec<u8>| {
            let middle = bytes.len() / 2;
            let length = bytes.len() / 8;
            bytes[middle..middle + length].copy_from_slice(&other[8192..8192 + length]);
        };
        let verdict = verdict_of(name, splice)?;
        let Verdict::Damaged { intact_percent } = verdict else {
            panic!("{name} should be damaged, not {verdict:?}")
        };
        let is_plausible = intact_percent.is_none_or(|percent| (5..=99).contains(&percent));
        assert!(is_plausible, "{name}: {intact_percent:?}");
    }
    Ok(())
}

#[test]
fn truncated_and_blank_files_are_damaged() -> TestResult {
    for name in ["a.jpg", "b.png", "g.mp4"] {
        let verdict = verdict_of(name, |bytes| bytes.truncate(bytes.len() * 2 / 3))?;
        assert!(matches!(verdict, Verdict::Damaged { .. }), "{name}: {verdict:?}");
    }
    let blank = verdict_of("a.jpg", |bytes| bytes.fill(0))?;
    assert_eq!(blank, Verdict::Damaged { intact_percent: Some(0) });
    Ok(())
}

#[test]
fn a_resumed_scan_finds_what_was_left_and_nothing_twice() -> TestResult {
    let source = Source::open_image(&fixture("raw.img"))?;
    let all = scan_image(&source)?;
    let position = all[7].content.first_offset().unwrap_or_default();
    let (found, expected) = all.split_at(7);

    let mut names = Vec::new();
    let mut searched = 0;
    resume(&source, position, found, &mut |event| match event {
        ScanEvent::Found(file) => names.push(file.name),
        ScanEvent::Searched(range) => searched += range.end - range.start,
        _ => {}
    })?;

    let expected: Vec<&str> = expected.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, expected);
    assert_eq!(searched, source.size());
    Ok(())
}

#[test]
fn diagnosis_tells_erased_free_space_from_used_space() -> TestResult {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("half.img");
    let mut bytes = vec![0; 8 << 20];
    bytes[4 << 20..].fill(0xA5);
    fs::write(&path, bytes)?;
    let half = diagnose(&Source::open_image(&path)?)?;
    assert_eq!((half.free, half.erased_percent), (8 << 20, 50));

    for name in ["ntfs.img", "exfat.img", "fat32.img"] {
        let source = Source::open_image(&fixture(name))?;
        let diagnosis = diagnose(&source)?;
        assert!(diagnosis.free > 0 && diagnosis.free < source.size(), "{name}: {diagnosis:?}");
    }
    Ok(())
}

#[test]
fn disk_images_are_identical_and_logged() -> TestResult {
    let source = Source::open_image(&fixture("exfat.img"))?;
    let folder = tempfile::tempdir()?;
    let mut last = 0;

    let image = create_image(&source, folder.path(), "card", &mut |done| last = done)?;

    let copy = Source::open_image(&image.path)?;
    assert_eq!((digest(&source)?, digest(&copy)?), (image.sha256.clone(), image.sha256.clone()));
    assert_eq!(last, source.size());
    let log = fs::read_to_string(folder.path().join("card.img.txt"))?;
    assert!(log.contains(&image.sha256) && !log.contains("INCOMPLETE"));
    assert_eq!(image.missing_from, None);
    Ok(())
}

#[test]
fn a_cancelled_image_leaves_nothing_behind() -> TestResult {
    let source = Source::open_image(&fixture("exfat.img"))?;
    let input = Cancellable { input: &source, cancelled: &AtomicBool::new(true) };
    let folder = tempfile::tempdir()?;
    let result = create_image(&input, folder.path(), "card", &mut |_| {});
    assert!(matches!(result, Err(error) if error.kind() == std::io::ErrorKind::Interrupted));
    assert_eq!(fs::read_dir(folder.path())?.count(), 0);
    Ok(())
}

/// A disk disconnected once its first bytes were read.
struct LostDisk<'a> {
    disk: &'a Source,
    readable: u64,
}

impl ReadAt for LostDisk<'_> {
    fn size(&self) -> u64 {
        self.disk.size()
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> std::io::Result<()> {
        if offset + buffer.len() as u64 > self.readable {
            const DEVICE_NOT_CONNECTED: i32 = 1167;
            return Err(std::io::Error::from_raw_os_error(DEVICE_NOT_CONNECTED));
        }
        self.disk.read_at(offset, buffer)
    }
}

#[test]
fn an_image_cut_by_a_lost_disk_is_kept_and_says_so() -> TestResult {
    const COPIED: u64 = 4 << 20;
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("disk");
    fs::write(&path, vec![7; 10 << 20])?;
    let disk = Source::open_image(&path)?;

    let input = LostDisk { disk: &disk, readable: 6 << 20 };
    let image = create_image(&input, folder.path(), "card", &mut |_| {})?;

    assert_eq!(image.missing_from, Some(COPIED));
    let copy = Source::open_image(&image.path)?;
    assert_eq!((copy.size(), digest(&copy)?), (COPIED, image.sha256));
    let log = fs::read_to_string(folder.path().join("card.img.txt"))?;
    assert!(log.contains("INCOMPLETE") && log.contains("from byte 4194304 on"), "{log}");
    assert!(log.contains(env!("CARGO_PKG_VERSION")), "{log}");

    let unreadable = LostDisk { disk: &disk, readable: 0 };
    assert!(create_image(&unreadable, folder.path(), "none", &mut |_| {}).is_err());
    assert!(!folder.path().join("none.img").exists());
    Ok(())
}

#[test]
fn a_lost_source_or_destination_stops_the_recovery() -> TestResult {
    let source = Source::open_image(&fixture("ntfs.img"))?;
    let files = scan_image(&source)?;
    let folder = tempfile::tempdir()?;
    let lost = LostDisk { disk: &source, readable: 0 };
    let report = recover(&lost, &files, folder.path(), &mut |_| {});
    assert_eq!(report.interruption.and_then(|error| error.raw_os_error()), Some(1167));
    assert_eq!((report.recovered.len(), report.failures.len()), (0, 0));

    // A file in the place of a folder: nothing can be written there.
    let file = tempfile::NamedTempFile::new()?;
    let report = recover(&source, &files, &file.path().join("folder"), &mut |_| {});
    assert!(report.interruption.is_some());
    assert_eq!((report.recovered.len(), report.failures.len()), (0, 0));
    Ok(())
}

/// Little-endian EXIF of a Canon photo taken near the Eiffel Tower.
fn exif() -> Vec<u8> {
    fn entry(tag: u16, kind: u16, count: u32, value: u32) -> Vec<u8> {
        let mut bytes = [tag.to_le_bytes(), kind.to_le_bytes()].concat();
        bytes.extend([count.to_le_bytes(), value.to_le_bytes()].concat());
        bytes
    }
    fn directory(entries: &[Vec<u8>]) -> Vec<u8> {
        let count = u8::try_from(entries.len()).unwrap_or_default();
        [vec![count, 0], entries.concat(), vec![0; 4]].concat()
    }
    let ascii = |text: [u8; 4]| u32::from_le_bytes(text);
    // Directories of 3, 1 and 4 entries at 8, 50 and 68, then values from 122.
    let mut tiff = b"II*\0\x08\0\0\0".to_vec();
    tiff.extend(directory(&[
        entry(272, 2, 13, 122),
        entry(34_665, 4, 1, 50),
        entry(34_853, 4, 1, 68),
    ]));
    tiff.extend(directory(&[entry(36_867, 2, 20, 135)]));
    tiff.extend(directory(&[
        entry(1, 2, 2, ascii(*b"N\0\0\0")),
        entry(2, 5, 3, 155),
        entry(3, 2, 2, ascii(*b"W\0\0\0")),
        entry(4, 5, 3, 179),
    ]));
    tiff.extend(b"Canon EOS R6\x002024:05:12 14:30:05\0");
    for value in [48_u32, 1, 30, 1, 0, 1, 2, 1, 15, 1, 0, 1] {
        tiff.extend(value.to_le_bytes());
    }
    [b"Exif\0\0".to_vec(), tiff].concat()
}

/// The JPEG fixture with EXIF and a thumbnail in front of its picture.
fn photo_with_thumbnail() -> Result<Vec<u8>, Box<dyn Error>> {
    let block = [exif(), fs::read(fixture("thumbnail.jpg"))?].concat();
    let length = u16::try_from(block.len() + 2)?.to_be_bytes();
    let photo = fs::read(fixture("media/a.jpg"))?;
    Ok([&photo[..2], &[0xFF, 0xE1], &length, &block, &photo[2..]].concat())
}

#[test]
fn nameless_photos_tell_their_date_camera_and_place() -> TestResult {
    let disk = tempfile::NamedTempFile::new()?;
    fs::write(disk.path(), [vec![0; 512], photo_with_thumbnail()?, vec![0; 512]].concat())?;
    let files = scan_image(&Source::open_image(disk.path())?)?;
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "2024-05-12 14.30.05 photo_1.jpg");
    assert_eq!(files[0].metadata.camera.as_deref(), Some("Canon EOS R6"));
    assert_eq!(files[0].metadata.taken.as_deref(), Some("2024-05-12 14:30:05"));
    assert_eq!(files[0].metadata.place, Some([48.5, -2.25]));
    Ok(())
}

#[test]
fn a_damaged_photo_comes_with_its_own_preview() -> TestResult {
    let folder = tempfile::tempdir()?;
    let photo = photo_with_thumbnail()?;
    let disk = folder.path().join("disk.img");
    fs::write(&disk, &photo[..photo.len() / 2])?;
    let source = Source::open_image(&disk)?;
    let files = scan_image(&source)?;

    let report = recover(&source, &files, folder.path(), &mut |_| {});

    assert_eq!(report.failures.len(), 0);
    let kinds: Vec<_> = report.recovered.iter().map(|file| file.copy).collect();
    assert_eq!(kinds, [CopyKind::Original, CopyKind::Preview]);
    assert_eq!(fs::read(&report.recovered[1].path)?, fs::read(fixture("thumbnail.jpg"))?);
    assert_eq!(report.recovered[1].file.verdict, Some(Verdict::Verified));
    Ok(())
}

/// A readable disk that reports one place as filled with zeros.
struct HoledDisk<'a> {
    disk: &'a Source,
    hole: Range<u64>,
}

impl ReadAt for HoledDisk<'_> {
    fn size(&self) -> u64 {
        self.disk.size()
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> std::io::Result<()> {
        self.disk.read_at(offset, buffer)
    }

    fn unreadable_in(&self, range: &Range<u64>) -> Vec<Range<u64>> {
        let hole = self.hole.start.max(range.start)..self.hole.end.min(range.end);
        std::iter::once(hole).filter(|hole| !hole.is_empty()).collect()
    }
}

#[test]
fn previews_and_rebuilt_videos_tell_what_could_not_be_read() -> TestResult {
    let folder = tempfile::tempdir()?;
    let photo = photo_with_thumbnail()?;
    let picture = fs::read(fixture("thumbnail.jpg"))?;
    let start =
        photo.windows(picture.len()).position(|part| part == picture).ok_or("no preview")?;
    let start = u64::try_from(start)?;
    let disk = folder.path().join("photo.img");
    fs::write(&disk, &photo[..photo.len() / 2])?;
    let source = Source::open_image(&disk)?;
    let files = scan_image(&source)?;
    for unread in [0, 5] {
        let input = HoledDisk { disk: &source, hole: 0..start + unread };
        let report = recover(&input, &files, folder.path(), &mut |_| {});
        let places = &report.recovered[1].unreadable;
        assert!(places.iter().all(|place| *place == (start..start + unread)), "{places:?}");
        assert_eq!(places.len(), usize::from(unread > 0));
    }

    let disk = folder.path().join("video.img");
    fs::write(&disk, cut_recording()?)?;
    let source = Source::open_image(&disk)?;
    let files = scan_image(&source)?;
    let input = HoledDisk { disk: &source, hole: 600..700 };
    let reference = Source::open_image(&fixture("reference.mp4"))?;
    let rebuilt = repair_video(&input, &files[0], &reference, folder.path(), &mut |_| {})?;
    assert_eq!(rebuilt.unreadable, std::iter::once(600..700).collect::<Vec<_>>());
    Ok(())
}

#[test]
fn thumbnail_caches_list_their_pictures() -> TestResult {
    let picture = fs::read(fixture("thumbnail.jpg"))?;
    let entry = |data: &[u8]| -> Result<Vec<u8>, Box<dyn Error>> {
        let mut entry = b"CMMM".to_vec();
        entry.extend(u32::try_from(56 + 4 + data.len())?.to_le_bytes());
        entry.extend(0xAB_u64.to_le_bytes());
        for length in [4, 0, u32::try_from(data.len())?] {
            entry.extend(length.to_le_bytes());
        }
        entry.resize(56 + 4, 0);
        entry.extend(data);
        Ok(entry)
    };
    let mut cache = b"CMMM\x20\0\0\0\x04\0\0\0\0\0\0\0\x18\0\0\0\0\0\0\0".to_vec();
    cache.extend([entry(&[])?, entry(&picture)?].concat());
    let file = tempfile::NamedTempFile::new()?;
    fs::write(file.path(), cache)?;

    let source = Source::open_image(file.path())?;
    let files = scan_image(&source)?;

    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "thumbnail_00000000000000ab.jpg");
    assert_eq!(files[0].origin, Origin::Thumbnail);
    assert_eq!(content(&source, &files[0])?, picture);
    Ok(())
}

/// The NTFS fixture, with the records of its deleted media marked as in use.
fn ntfs_before_deletion() -> std::io::Result<Vec<u8>> {
    let mut image = fs::read(fixture("ntfs.img"))?;
    for start in (0..image.len() - 1024).step_by(512) {
        let is_deleted_file = image[start..].starts_with(b"FILE") && image[start + 22] == 0;
        if is_deleted_file {
            image[start + 22] = 1;
        }
    }
    Ok(image)
}

#[test]
fn a_snapshot_lists_what_was_deleted_since() -> TestResult {
    let before = tempfile::NamedTempFile::new()?;
    fs::write(before.path(), ntfs_before_deletion()?)?;
    let snapshot = Source::open_image(before.path())?;
    let current = Source::open_image(&fixture("ntfs.img"))?;
    let missing = |current: &Source| -> std::io::Result<Vec<FoundFile>> {
        let mut files = Vec::new();
        compare(&snapshot, current, &mut |event| {
            if let ScanEvent::Found(file) = event {
                files.push(file);
            }
        })?;
        files.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(files)
    };

    let files = missing(&current)?;

    let names: Vec<_> = files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["clip.mp4", "plage au coucher du soleil.jpg"]);
    assert!(files.iter().all(|file| file.origin == Origin::Snapshot));
    assert_eq!(content(&snapshot, &files[0])?, fs::read(fixture("media/g.mp4"))?);
    assert_eq!(missing(&snapshot)?.len(), 0);

    // Still at the same path, with another date.
    let mut image = ntfs_before_deletion()?;
    let name: Vec<u8> = "clip.mp4".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let record = (0..image.len() - 1024)
        .step_by(512)
        .find(|start| {
            image[*start..].starts_with(b"FILE")
                && image[*start..start + 1024].windows(name.len()).any(|part| part == name)
        })
        .ok_or("clip.mp4 has no record")?;
    let standard_information = record + usize::from(image[record + 20]);
    let value = standard_information + usize::from(image[standard_information + 20]);
    image[value + 12] ^= 1;
    let changed = tempfile::NamedTempFile::new()?;
    fs::write(changed.path(), image)?;
    let files = missing(&Source::open_image(changed.path())?)?;
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "clip.mp4");
    Ok(())
}

/// Bytes to write at a position.
type Patch<'a> = (usize, &'a [u8]);

/// The fixture `name` with some bytes replaced, on a disk of its own.
fn patched(
    name: &str,
    patches: &[Patch],
) -> Result<(tempfile::NamedTempFile, Source), Box<dyn Error>> {
    let mut image = fs::read(fixture(name))?;
    for (position, bytes) in patches {
        image[*position..position + bytes.len()].copy_from_slice(bytes);
    }
    let file = tempfile::NamedTempFile::new()?;
    fs::write(file.path(), image)?;
    let source = Source::open_image(file.path())?;
    Ok((file, source))
}

#[test]
fn folders_containing_themselves_are_read_once() -> TestResult {
    // Gives a folder inside `Photos` the position of `Photos`: cluster 6 on exFAT, 3 on
    // FAT32, where the folder must also be marked as live again.
    let cases: [(&str, &[Patch]); 2] = [
        ("exfat.img", &[(2_113_536 + 32 + 20, &[6])]),
        ("fat32.img", &[(49_760, b"V"), (49_760 + 26, &[3])]),
    ];
    for (name, patches) in cases {
        let (_file, source) = patched(name, patches)?;
        let files = scan_with(&source, Depth::Quick)?;
        let paths: Vec<_> = files.iter().map(|file| (&*file.folder, &*file.name)).collect();
        assert_eq!(paths, [("Photos", "clip.mp4")], "{name}");
    }
    Ok(())
}

#[test]
fn cyclic_chains_of_any_declared_length_end_with_the_volume() -> TestResult {
    const ENDLESS: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F];
    let cases: [(&str, &[Patch]); 2] = [
        // `clip.mp4`: a chain it must follow, of one cluster leading to itself.
        (
            "exfat.img",
            &[
                (2_113_632 + 32 + 1, &[1]),
                (2_113_632 + 32 + 24, &ENDLESS),
                (1_048_576 + 28 * 4, &[28, 0, 0, 0]),
            ],
        ),
        // `Photos`: the same for the folder itself.
        ("fat32.img", &[(16_384 + 3 * 4, &[3, 0, 0, 0])]),
    ];
    for (name, patches) in cases {
        let (_file, source) = patched(name, patches)?;
        let files = scan_with(&source, Depth::Quick)?;
        let clip = files.iter().find(|file| file.name == "clip.mp4").ok_or("clip.mp4 is gone")?;
        assert!(clip.content.length() <= source.size(), "{name}");
    }
    Ok(())
}

#[test]
fn encrypted_media_is_counted() -> TestResult {
    let image = fs::read(fixture("ntfs.img"))?;
    let name: Vec<u8> = "clip.mp4".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let name = image.windows(name.len()).position(|part| part == name).ok_or("no clip.mp4")?;
    let data =
        name + image[name..].windows(4).position(|kind| kind == [0x80, 0, 0, 0]).ok_or("?")?;
    let (_file, source) = patched("ntfs.img", &[(data + 13, &[0x40])])?;
    let mut names = Vec::new();
    let mut skipped = Vec::new();
    scan(&source, Depth::Quick, &mut |event| match event {
        ScanEvent::Found(file) => names.push(file.name),
        ScanEvent::Skipped(count) => skipped.push(count),
        _ => {}
    })?;
    resume(&source, source.size(), &[], &mut |event| {
        if let ScanEvent::Skipped(count) = event {
            skipped.push(count);
        }
    })?;
    assert_eq!(skipped, [1, 1]);
    assert_eq!(names, ["plage au coucher du soleil.jpg"]);
    Ok(())
}

/// A recording cut before its index was written, as cameras leave it.
fn cut_recording() -> Result<Vec<u8>, Box<dyn Error>> {
    let mut video = fs::read(fixture("unfinished.mp4"))?;
    let index = video.windows(4).position(|bytes| bytes == b"moov").ok_or("no index")?;
    video.truncate(index - 4);
    let media = video.windows(4).position(|bytes| bytes == b"mdat").ok_or("no media")?;
    video[media - 4..media].fill(0);
    Ok(video)
}

#[test]
fn a_cut_recording_is_found_and_rebuilt_from_a_healthy_one() -> TestResult {
    let folder = tempfile::tempdir()?;
    let disk = folder.path().join("disk.img");
    fs::write(&disk, cut_recording()?)?;
    let source = Source::open_image(&disk)?;
    let files = scan_image(&source)?;
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].condition, Condition::Partial);

    let reference = Source::open_image(&fixture("reference.mp4"))?;
    let rebuilt = repair_video(&source, &files[0], &reference, folder.path(), &mut |_| {})?;

    assert_eq!(rebuilt.copy, CopyKind::Rebuilt);
    assert_eq!(rebuilt.file.verdict, Some(Verdict::Consistent));
    assert_eq!(rebuilt.file.name, "video_0 (rebuilt).mp4");
    // Same key frames, frame sizes, durations and display order as the real index.
    let (rebuilt, original) = (fs::read(rebuilt.path)?, fs::read(fixture("unfinished.mp4"))?);
    let table = |video: &[u8], kind: &[u8]| {
        let start = video.windows(4).position(|bytes| bytes == kind)?;
        let length = u32::from_be_bytes(video[start - 4..start].try_into().ok()?);
        Some(video[start..start - 4 + usize::try_from(length).ok()?].to_vec())
    };
    for kind in [b"stts", b"stss", b"stsz"] {
        assert!(table(&original, kind).is_some());
        assert_eq!(table(&rebuilt, kind), table(&original, kind));
    }
    Ok(())
}

#[test]
fn a_useless_model_leaves_no_file_behind() -> TestResult {
    let folder = tempfile::tempdir()?;
    let disk = tempfile::NamedTempFile::new()?;
    fs::write(disk.path(), cut_recording()?)?;
    let source = Source::open_image(disk.path())?;
    let files = scan_image(&source)?;
    let reference = Source::open_image(&fixture("media/a.jpg"))?;
    assert!(repair_video(&source, &files[0], &reference, folder.path(), &mut |_| {}).is_err());
    assert_eq!(fs::read_dir(folder.path())?.count(), 0);
    Ok(())
}
