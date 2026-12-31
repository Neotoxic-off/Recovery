//! Cameras number their files, so a missing number hints at a missing photo.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// With fewer files, numbers say nothing about how they were given.
const MIN_KNOWN: usize = 5;
/// A longer jump is a new card or a reset counter, not deleted photos.
const MAX_MISSING: u32 = 200;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap {
    pub folder: String,
    /// First and last missing names, without extension.
    pub first: String,
    pub last: String,
    pub count: u32,
}

/// Finds missing numbers among the `(folder, name)` pairs, deleted files included.
/// A gap between two camera folders is given to the first.
pub fn find_gaps<'a>(names: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<Gap> {
    let mut series: BTreeMap<(&str, &str, usize), BTreeSet<u32>> = BTreeMap::new();
    for (folder, name) in names {
        if let Some((prefix, digits, number)) = parse(name) {
            series.entry((folder, prefix, digits)).or_default().insert(number);
        }
    }
    let mut gaps = Vec::new();
    // The last folder of each camera series, in the order of their numbers.
    let mut previous = BTreeMap::new();
    for ((folder, prefix, digits), numbers) in series {
        let gap = |folder: &str, before: u32, after: u32| {
            let count = after.checked_sub(before + 1)?;
            let name = |number: u32| format!("{prefix}{number:0digits$}");
            (1..=MAX_MISSING).contains(&count).then(|| Gap {
                folder: folder.to_owned(),
                first: name(before + 1),
                last: name(after - 1),
                count,
            })
        };
        if let Some((parent, position)) = camera_folder(folder)
            && let (Some(first), Some(last)) = (numbers.first(), numbers.last())
        {
            let current = (folder, position, *last, numbers.len());
            // A restarted counter goes back, which is no gap.
            if let Some((earlier, earlier_position, before, known)) =
                previous.insert((parent, prefix, digits), current)
                && earlier_position < position
                && known + numbers.len() >= MIN_KNOWN
            {
                gaps.extend(gap(earlier, before, *first));
            }
        }
        if numbers.len() >= MIN_KNOWN {
            let pairs = numbers.iter().zip(numbers.iter().skip(1));
            gaps.extend(pairs.filter_map(|(before, after)| gap(folder, *before, *after)));
        }
    }
    gaps
}

/// Splits `DCIM\100CANON` into `DCIM` and `100`. Cameras name their folders with
/// three digits, then five characters.
fn camera_folder(path: &str) -> Option<(&str, &str)> {
    let (parent, name) = path.rsplit_once('\\').unwrap_or(("", path));
    let (position, label) = name.split_at_checked(3)?;
    let is_camera = position.bytes().all(|letter| letter.is_ascii_digit())
        && label.len() == 5
        && label.bytes().all(|letter| letter.is_ascii_alphanumeric() || letter == b'_');
    is_camera.then_some((parent, position))
}

/// Splits `IMG_0412.JPG` into `IMG_`, 4 digits and 412. Names made of a date
/// or a time are not numbered.
fn parse(name: &str) -> Option<(&str, usize, u32)> {
    let stem = name.rsplit_once('.')?.0;
    let prefix = stem.trim_end_matches(|letter: char| letter.is_ascii_digit());
    let digits = stem.len() - prefix.len();
    let has_date = prefix.bytes().filter(u8::is_ascii_digit).count() >= 6;
    // The iPhone names its edited copies `IMG_E0412`, one now and then.
    let is_edit = prefix.eq_ignore_ascii_case("IMG_E");
    let is_numbered = matches!(digits, 4 | 5) && !prefix.is_empty() && !has_date && !is_edit;
    is_numbered.then(|| Some((prefix, digits, stem[prefix.len()..].parse().ok()?)))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gaps(names: &[&str]) -> Vec<(String, String, u32)> {
        let found = find_gaps(names.iter().map(|name| ("DCIM", *name)));
        found.into_iter().map(|gap| (gap.first, gap.last, gap.count)).collect()
    }

    #[test]
    fn missing_numbers_are_named_whatever_the_file_type() {
        let names =
            ["IMG_0409.JPG", "IMG_0410.MOV", "IMG_0411.JPG", "IMG_0414.JPG", "IMG_0416.CR3"];
        let expected = [
            ("IMG_0412".to_owned(), "IMG_0413".to_owned(), 2),
            ("IMG_0415".to_owned(), "IMG_0415".to_owned(), 1),
        ];
        assert_eq!(gaps(&names), expected);
    }

    #[test]
    fn few_files_or_far_numbers_are_no_series() {
        assert_eq!(gaps(&["IMG_0001.JPG", "IMG_0003.JPG"]), []);
        let reset = ["A0001.JPG", "A0002.JPG", "A0003.JPG", "A0004.JPG", "A0900.JPG"];
        assert_eq!(gaps(&reset), []);
    }

    #[test]
    fn a_gap_between_camera_folders_is_seen() {
        let first = r"DCIM\100CANON";
        let expected = Gap {
            folder: first.to_owned(),
            first: "IMG_0413".to_owned(),
            last: "IMG_0419".to_owned(),
            count: 7,
        };
        // The second folder, its first number, and whether there is a gap.
        let cases = [
            (r"DCIM\101CANON", 420, true),
            (r"DCIM\101_0512", 420, true),
            (r"DCIM\103CANON", 420, true),
            (r"DCIM\101CANON", 413, false),
            // The counter started again, or the card comes from another camera.
            (r"DCIM\101CANON", 1, false),
            (r"DCIM\101CANON", 412, false),
            (r"DCIM\101CANON", 900, false),
            (r"DCIM\100NIKON", 420, false),
            (r"Copy\101CANON", 420, false),
            (r"DCIM\101 Rome", 420, false),
            (r"DCIM\Rome", 420, false),
        ];
        for (second, start, is_gap) in cases {
            let numbers = (408..=412).map(|number| (first, number));
            let numbers = numbers.chain((start..start + 3).map(|number| (second, number)));
            let names: Vec<_> =
                numbers.map(|(folder, number)| (folder, format!("IMG_{number:04}.JPG"))).collect();
            let gaps = find_gaps(names.iter().map(|(folder, name)| (*folder, name.as_str())));
            let expected = if is_gap { vec![expected.clone()] } else { vec![] };
            assert_eq!(gaps, expected, "{second} from {start}");
        }
    }

    #[test]
    fn dates_and_plain_names_are_not_numbers() {
        assert_eq!(parse("IMG_20240512_143005.jpg"), None);
        assert_eq!(parse("IMG-20240512-WA0012.jpg"), None);
        assert_eq!(parse("été.jpg"), None);
        assert_eq!(parse("2024.jpg"), None);
        assert_eq!(parse("DSC01234.ARW"), Some(("DSC", 5, 1234)));
    }
}
