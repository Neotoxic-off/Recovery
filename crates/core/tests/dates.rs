//! FAT32 and some exFAT devices store the time their clock showed, without its time zone.

use std::error::Error;
use std::fs;
use std::path::Path;

use recovery_core::{Depth, ScanEvent, Source, scan};

/// Time zone of the change of `clip.mp4` in the exFAT image.
const UTC_OFFSET: usize = 2_113_632 + 23;

/// The date of `clip.mp4` and whether it is local.
fn date(disk: &[u8]) -> Result<(Option<i64>, bool), Box<dyn Error>> {
    let image = tempfile::NamedTempFile::new()?;
    fs::write(image.path(), disk)?;
    let mut date = Err("clip.mp4 is gone".into());
    scan(&Source::open_image(image.path())?, Depth::Quick, &mut |event| {
        if let ScanEvent::Found(file) = event
            && file.name == "clip.mp4"
        {
            date = Ok((file.modified, file.modified_is_local));
        }
    })?;
    date
}

#[test]
fn dates_without_a_time_zone_are_told() -> Result<(), Box<dyn Error>> {
    let fixture =
        |name| fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name));
    assert!(!date(&fixture("ntfs.img")?)?.1);
    assert!(date(&fixture("fat32.img")?)?.1);

    let mut disk = fixture("exfat.img")?;
    disk[UTC_OFFSET] = 0;
    let (shown, is_local) = date(&disk)?;
    assert!(is_local);
    // Two hours ahead of UTC.
    disk[UTC_OFFSET] = 0x80 | 8;
    assert_eq!(date(&disk)?, (shown.map(|time| time - 2 * 3_600_000), false));
    Ok(())
}
