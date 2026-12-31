//! Copies a whole drive to a raw image, so that a failing disk is read only once.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::bytes::index;
use crate::recover::{create_unique, hex};
use crate::source::ReadAt;

const COPY_LENGTH: u64 = 4 * 1024 * 1024;

#[derive(Debug)]
pub struct DiskImage {
    pub path: PathBuf,
    pub sha256: String,
    /// Places the disk could not read; the image has zeros there.
    pub unreadable: Vec<Range<u64>>,
    /// Where the copy stopped because the source was lost; the image ends there.
    pub missing_from: Option<u64>,
}

/// Writes `name`.img in `folder`, with a log of its digest and unreadable places.
/// A source lost on the way leaves a shorter image: a dying disk may not allow another
/// try. Any other failure removes it. `progress` receives the bytes copied so far.
///
/// # Errors
/// Fails when nothing can be read, the folder cannot hold the image, or on cancellation.
pub fn create_image(
    input: &dyn ReadAt,
    folder: &Path,
    name: &str,
    progress: &mut dyn FnMut(u64),
) -> io::Result<DiskImage> {
    let (output, path) = create_unique(folder, &format!("{name}.img"))?;
    let copied = copy(input, &output, progress);
    drop(output);
    let image = match copied {
        Ok((sha256, missing_from)) => {
            let unreadable = input.unreadable_in(&(0..missing_from.unwrap_or(input.size())));
            DiskImage { path, sha256, unreadable, missing_from }
        }
        Err(error) => {
            fs::remove_file(&path)?;
            return Err(error);
        }
    };
    write_log(&image, input.size())?;
    Ok(image)
}

/// Returns the digest of the bytes written, and where the source was lost.
fn copy(
    input: &dyn ReadAt,
    mut output: &File,
    progress: &mut dyn FnMut(u64),
) -> io::Result<(String, Option<u64>)> {
    // Fails now rather than after hours when there is not enough space.
    output.set_len(input.size())?;
    let mut hasher = Sha256::new();
    let mut buffer = Vec::new();
    let mut position = 0;
    let mut missing_from = None;
    while position < input.size() {
        buffer.resize(index(COPY_LENGTH.min(input.size() - position)), 0);
        if let Err(error) = input.read_at(position, &mut buffer) {
            if error.kind() == ErrorKind::Interrupted || position == 0 {
                return Err(error);
            }
            output.set_len(position)?;
            missing_from = Some(position);
            break;
        }
        output.write_all(&buffer)?;
        hasher.update(&buffer);
        position += buffer.len() as u64;
        progress(position);
    }
    output.sync_all()?;
    Ok((hex(&hasher.finalize()), missing_from))
}

fn write_log(image: &DiskImage, size: u64) -> io::Result<()> {
    let mut path = image.path.clone().into_os_string();
    path.push(".txt");
    let mut log = File::create_new(path)?;
    writeln!(log, "Recovery {}\r", env!("CARGO_PKG_VERSION"))?;
    if let Some(position) = image.missing_from {
        writeln!(log, "INCOMPLETE IMAGE: the source was lost while it was being read.\r")?;
        writeln!(log, "Everything from byte {position} on is missing, out of {size} bytes.\r")?;
    }
    let written = image.missing_from.unwrap_or(size);
    writeln!(log, "Size: {written} bytes\r\nSHA-256: {}\r", image.sha256)?;
    writeln!(log, "Unreadable places, filled with zeros: {}\r", image.unreadable.len())?;
    for Range { start, end } in &image.unreadable {
        writeln!(log, "{start} to {end}\r")?;
    }
    Ok(())
}
