//! Copies a whole drive to a raw image, so that a failing disk is read only once.

use std::fs::{self, File};
use std::io::{self, Write};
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
}

/// Writes `name`.img in `folder`, with a log of its digest and unreadable places.
/// An incomplete image is removed. `progress` receives the bytes copied so far.
///
/// # Errors
/// Fails when the source is lost, the folder cannot hold the image, or on cancellation.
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
        Ok(sha256) => {
            DiskImage { path, sha256, unreadable: input.unreadable_in(&(0..input.size())) }
        }
        Err(error) => {
            fs::remove_file(&path)?;
            return Err(error);
        }
    };
    write_log(&image, input.size())?;
    Ok(image)
}

fn copy(
    input: &dyn ReadAt,
    mut output: &File,
    progress: &mut dyn FnMut(u64),
) -> io::Result<String> {
    // Fails now rather than after hours when there is not enough space.
    output.set_len(input.size())?;
    let mut hasher = Sha256::new();
    let mut buffer = Vec::new();
    let mut position = 0;
    while position < input.size() {
        buffer.resize(index(COPY_LENGTH.min(input.size() - position)), 0);
        input.read_at(position, &mut buffer)?;
        output.write_all(&buffer)?;
        hasher.update(&buffer);
        position += buffer.len() as u64;
        progress(position);
    }
    output.sync_all()?;
    Ok(hex(&hasher.finalize()))
}

fn write_log(image: &DiskImage, size: u64) -> io::Result<()> {
    let mut path = image.path.clone().into_os_string();
    path.push(".txt");
    let mut log = File::create_new(path)?;
    writeln!(log, "Size: {size} bytes\r\nSHA-256: {}\r", image.sha256)?;
    writeln!(log, "Unreadable places, filled with zeros: {}\r", image.unreadable.len())?;
    for Range { start, end } in &image.unreadable {
        writeln!(log, "{start} to {end}\r")?;
    }
    Ok(())
}
