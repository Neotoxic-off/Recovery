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
/// shortcut: folders are read one by one, so a gap between two of them is not seen.
pub fn find_gaps<'a>(names: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<Gap> {
    let mut series: BTreeMap<(&str, &str, usize), BTreeSet<u32>> = BTreeMap::new();
    for (folder, name) in names {
        if let Some((prefix, digits, number)) = parse(name) {
            series.entry((folder, prefix, digits)).or_default().insert(number);
        }
    }
    let mut gaps = Vec::new();
    for ((folder, prefix, digits), numbers) in series {
        if numbers.len() < MIN_KNOWN {
            continue;
        }
        for (before, after) in numbers.iter().zip(numbers.iter().skip(1)) {
            let count = after - before - 1;
            if (1..=MAX_MISSING).contains(&count) {
                let name = |number: u32| format!("{prefix}{number:0digits$}");
                gaps.push(Gap {
                    folder: folder.to_owned(),
                    first: name(before + 1),
                    last: name(after - 1),
                    count,
                });
            }
        }
    }
    gaps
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
    fn dates_and_plain_names_are_not_numbers() {
        assert_eq!(parse("IMG_20240512_143005.jpg"), None);
        assert_eq!(parse("IMG-20240512-WA0012.jpg"), None);
        assert_eq!(parse("été.jpg"), None);
        assert_eq!(parse("2024.jpg"), None);
        assert_eq!(parse("DSC01234.ARW"), Some(("DSC", 5, 1234)));
    }
}
