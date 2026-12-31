use recovery_core::{Condition, FoundFile, Kind};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Tally {
    files: u64,
    size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExtensionStats {
    extension: String,
    kind: Kind,
    good: Tally,
    partial: Tally,
    lost: Tally,
}

/// Totals by extension, in order of discovery.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Stats(Vec<ExtensionStats>);

impl Stats {
    pub fn new(files: &[FoundFile]) -> Self {
        let mut stats = Self::default();
        for file in files {
            stats.add(file);
        }
        stats
    }

    pub fn add(&mut self, file: &FoundFile) {
        let extension = file.name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
        let position = self.0.iter().position(|stats| stats.extension == extension);
        let position = position.unwrap_or_else(|| {
            let (good, partial, lost) = Default::default();
            self.0.push(ExtensionStats { extension, kind: file.kind, good, partial, lost });
            self.0.len() - 1
        });
        let stats = &mut self.0[position];
        let tally = match file.condition {
            Condition::Good => &mut stats.good,
            Condition::Partial => &mut stats.partial,
            Condition::Lost => &mut stats.lost,
        };
        tally.files += 1;
        tally.size += file.size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use recovery_core::{Content, Metadata, Origin};

    fn file(name: &str, condition: Condition) -> FoundFile {
        FoundFile {
            name: name.to_owned(),
            folder: String::new(),
            kind: Kind::Image,
            size: 10,
            modified: None,
            modified_is_local: false,
            metadata: Metadata::default(),
            condition,
            flaw: None,
            verdict: None,
            origin: Origin::Filesystem,
            mime: "image/jpeg",
            content: Content::Resident(Vec::new()),
        }
    }

    #[test]
    fn add_groups_by_extension_in_any_case_and_by_condition() {
        let mut stats = Stats::default();
        stats.add(&file("a.JPG", Condition::Good));
        stats.add(&file("b.png", Condition::Partial));
        stats.add(&file("c.jpg", Condition::Good));
        stats.add(&file("d.jpg", Condition::Lost));

        let [jpg, png] = &stats.0[..] else { panic!("two extensions expected") };
        assert_eq!((jpg.extension.as_str(), png.extension.as_str()), ("jpg", "png"));
        assert_eq!(jpg.good, Tally { files: 2, size: 20 });
        assert_eq!(jpg.lost, Tally { files: 1, size: 10 });
        assert_eq!(png.partial, Tally { files: 1, size: 10 });
    }
}
