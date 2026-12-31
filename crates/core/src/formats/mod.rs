//! Known media formats: by extension for named files, by content for the rest.

mod bmff;
mod chunked;
mod jpeg;
mod jpeg_check;
mod matroska;
mod metadata;
pub mod preview;
pub mod repair;
mod samples;
mod stream;
mod tiff;
mod verdict;
mod window;

use std::io;

use serde::{Deserialize, Serialize};

use crate::source::ReadAt;
pub use metadata::Metadata;
pub use verdict::Verdict;
use window::Window;

/// Bytes `Family::detect` needs to recognise every family.
pub const HEAD_LENGTH: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Image,
    Video,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Format {
    pub extension: &'static str,
    pub kind: Kind,
    pub mime: &'static str,
    /// `None` when the content cannot be recognised, only the name.
    pub family: Option<Family>,
}

/// Container layouts, each shared by several formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Jpeg,
    Png,
    Gif,
    Riff,
    Bmp,
    Tiff,
    Bmff,
    Matroska,
    TransportStream,
    Asf,
    Raf,
    Psd,
    Flv,
    ProgramStream,
}

/// The real extent of a file, read from its own structure.
#[derive(Debug, PartialEq, Eq)]
pub struct Measured {
    pub extension: &'static str,
    pub length: u64,
    pub complete: bool,
    /// Its media runs to the end of the input, wherever the file really ends.
    pub is_open_ended: bool,
}

const fn image(extension: &'static str, mime: &'static str, family: Option<Family>) -> Format {
    Format { extension, kind: Kind::Image, mime, family }
}

const fn video(extension: &'static str, mime: &'static str, family: Option<Family>) -> Format {
    Format { extension, kind: Kind::Video, mime, family }
}

const UNKNOWN_MIME: &str = "application/octet-stream";

static FORMATS: &[Format] = &[
    image("jpg", "image/jpeg", Some(Family::Jpeg)),
    image("jpeg", "image/jpeg", Some(Family::Jpeg)),
    image("jpe", "image/jpeg", Some(Family::Jpeg)),
    image("jfif", "image/jpeg", Some(Family::Jpeg)),
    image("png", "image/png", Some(Family::Png)),
    image("gif", "image/gif", Some(Family::Gif)),
    image("webp", "image/webp", Some(Family::Riff)),
    image("bmp", "image/bmp", Some(Family::Bmp)),
    image("heic", "image/heic", Some(Family::Bmff)),
    image("heif", "image/heif", Some(Family::Bmff)),
    image("avif", "image/avif", Some(Family::Bmff)),
    image("tif", "image/tiff", Some(Family::Tiff)),
    image("tiff", "image/tiff", Some(Family::Tiff)),
    image("dng", UNKNOWN_MIME, Some(Family::Tiff)),
    image("cr2", UNKNOWN_MIME, Some(Family::Tiff)),
    image("cr3", UNKNOWN_MIME, Some(Family::Bmff)),
    image("nef", UNKNOWN_MIME, Some(Family::Tiff)),
    image("arw", UNKNOWN_MIME, Some(Family::Tiff)),
    image("orf", UNKNOWN_MIME, Some(Family::Tiff)),
    image("pef", UNKNOWN_MIME, Some(Family::Tiff)),
    image("rw2", UNKNOWN_MIME, Some(Family::Tiff)),
    image("raf", UNKNOWN_MIME, Some(Family::Raf)),
    image("psd", UNKNOWN_MIME, Some(Family::Psd)),
    video("mp4", "video/mp4", Some(Family::Bmff)),
    video("m4v", "video/mp4", Some(Family::Bmff)),
    video("mov", "video/mp4", Some(Family::Bmff)),
    video("qt", "video/mp4", Some(Family::Bmff)),
    video("3gp", "video/3gpp", Some(Family::Bmff)),
    video("3g2", "video/3gpp2", Some(Family::Bmff)),
    video("insv", "video/mp4", Some(Family::Bmff)),
    video("mkv", "video/x-matroska", Some(Family::Matroska)),
    video("webm", "video/webm", Some(Family::Matroska)),
    video("avi", "video/x-msvideo", Some(Family::Riff)),
    video("wmv", "video/x-ms-wmv", Some(Family::Asf)),
    video("mts", "video/mp2t", Some(Family::TransportStream)),
    video("m2ts", "video/mp2t", Some(Family::TransportStream)),
    video("ts", "video/mp2t", Some(Family::TransportStream)),
    video("mpg", "video/mpeg", Some(Family::ProgramStream)),
    video("mpeg", "video/mpeg", Some(Family::ProgramStream)),
    video("vob", "video/mpeg", Some(Family::ProgramStream)),
    video("flv", "video/x-flv", Some(Family::Flv)),
];

impl Format {
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<&'static Self> {
        FORMATS.iter().find(|format| format.extension.eq_ignore_ascii_case(extension))
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<&'static Self> {
        Self::from_extension(name.rsplit_once('.')?.1)
    }
}

impl Family {
    pub fn detect(head: &[u8]) -> Option<Self> {
        match head {
            [0xFF, 0xD8, 0xFF, 0xC0..=0xFE, ..] => Some(Self::Jpeg),
            [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', ..] => Some(Self::Png),
            [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(Self::Gif),
            _ if chunked::is_riff(head) => Some(Self::Riff),
            _ if tiff::is_tiff(head) => Some(Self::Tiff),
            [0x1A, 0x45, 0xDF, 0xA3, ..] => Some(Self::Matroska),
            [b'B', b'M', ..] if chunked::is_bmp(head) => Some(Self::Bmp),
            _ if bmff::is_first_box(head) => Some(Self::Bmff),
            _ if stream::is_asf(head) => Some(Self::Asf),
            _ if head.starts_with(b"FUJIFILMCCD-RAW ") => Some(Self::Raf),
            [b'8', b'B', b'P', b'S', 0, 1 | 2, ..] => Some(Self::Psd),
            // Only the audio and video flags may be set; the header is 9 bytes long.
            [b'F', b'L', b'V', 1, 1 | 4 | 5, 0, 0, 0, 9, ..] => Some(Self::Flv),
            _ if stream::is_program(head) => Some(Self::ProgramStream),
            _ if stream::packet_layout(head).is_some() => Some(Self::TransportStream),
            _ => None,
        }
    }

    /// Whether `measure` hops over the content instead of reading all of it.
    pub fn is_quick_to_measure(self) -> bool {
        matches!(self, Self::Bmff | Self::Riff | Self::Matroska | Self::Asf)
    }

    /// `None` when the content is not a usable file of this family.
    pub fn measure(self, input: &dyn ReadAt) -> io::Result<Option<Measured>> {
        let mut window = Window::new(input);
        match self {
            Self::Jpeg => jpeg::measure(&mut window),
            Self::Png => chunked::measure_png(&mut window),
            Self::Gif => chunked::measure_gif(&mut window),
            Self::Riff => chunked::measure_riff(&mut window),
            Self::Bmp => chunked::measure_bmp(&mut window),
            Self::Tiff => tiff::measure(&mut window),
            Self::Bmff => bmff::measure(&mut window),
            Self::Matroska => matroska::measure(&mut window),
            Self::TransportStream => stream::measure_transport(&mut window),
            Self::Asf => stream::measure_asf(&mut window),
            // Their length is not written anywhere cheap to read: only named files are
            // recognised, none is carved.
            Self::Raf | Self::Psd | Self::Flv | Self::ProgramStream => Ok(None),
        }
    }

    pub fn metadata(self, input: &dyn ReadAt) -> io::Result<Metadata> {
        match self {
            Self::Jpeg | Self::Tiff => metadata::read_photo(input, self == Self::Tiff),
            Self::Bmff => {
                let video = metadata::read_video(input)?;
                if video == Metadata::default() {
                    return metadata::read_photo(input, false);
                }
                Ok(video)
            }
            _ => Ok(Metadata::default()),
        }
    }

    /// Reads the whole file to tell whether it is sound to the end.
    pub fn verify(self, input: &dyn ReadAt) -> io::Result<Verdict> {
        if matches!(self, Self::Raf | Self::Psd | Self::Flv | Self::ProgramStream) {
            return Ok(Verdict::Unchecked);
        }
        let Some(measured) = self.measure(input)? else { return Ok(Verdict::damaged(0, 1)) };
        let mut window = Window::new(input);
        match self {
            Self::Jpeg => jpeg_check::verify(&mut window),
            Self::Png => chunked::verify_png(&mut window),
            Self::Bmff if !measured.complete => Ok(Verdict::Damaged { intact_percent: None }),
            _ if !measured.complete => Ok(Verdict::damaged(measured.length, input.size())),
            Self::Bmff => samples::verify(&mut window),
            _ => Ok(Verdict::Unchecked),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Content, ContentReader};

    struct NoDisk;

    impl ReadAt for NoDisk {
        fn size(&self) -> u64 {
            0
        }

        fn read_at(&self, _offset: u64, _buffer: &mut [u8]) -> io::Result<()> {
            Err(io::Error::other("the content is not on a disk"))
        }
    }

    #[test]
    fn from_name_uses_the_last_extension_in_any_case() {
        let extension = |name| Format::from_name(name).map(|format| format.extension);
        assert_eq!(extension("IMG_01.old.JPG"), Some("jpg"));
        assert_eq!(extension("notes.txt"), None);
        assert_eq!(extension("jpg"), None);
    }

    #[test]
    fn detect_rejects_empty_and_blank_content() {
        assert_eq!(Family::detect(&[]), None);
        assert_eq!(Family::detect(&[0; HEAD_LENGTH]), None);
        assert_eq!(Family::detect(&[0xFF; HEAD_LENGTH]), None);
    }

    #[test]
    fn formats_without_a_length_are_recognised_but_not_measured() -> io::Result<()> {
        let cases: [(&[u8], &str); 7] = [
            (b"FUJIFILMCCD-RAW 0201", "raf"),
            (b"8BPS\x00\x01", "psd"),
            (b"FLV\x01\x05\x00\x00\x00\x09", "flv"),
            (b"\x00\x00\x01\xBA\x44\x00", "vob"),
            (b"\x00\x00\x01\xBA\x21\x00", "mpeg"),
            (b"\x00\x00\x01\xB3\x16\x00", "mpg"),
            (b"\x00\x00\x01\xBA\x00\x00", "txt"),
        ];
        for (start, extension) in cases {
            let head = [start, &[0; HEAD_LENGTH]].concat();
            let family = Family::detect(&head);
            assert_eq!(family, Format::from_extension(extension).and_then(|format| format.family));
            let Some(family) = family else { continue };
            let content = Content::Resident(head);
            let input = ContentReader::new(&NoDisk, &content, u64::MAX);
            assert_eq!(family.measure(&input)?, None, "{extension}");
            assert_eq!(family.verify(&input)?, Verdict::Unchecked, "{extension}");
        }
        Ok(())
    }
}
