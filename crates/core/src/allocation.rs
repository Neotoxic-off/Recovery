use std::ops::Range;

use crate::bytes::index;
use crate::content::Extent;

/// Which clusters of a volume are used by live files.
pub struct Allocation {
    pub bitmap: Vec<u8>,
    pub cluster_size: u64,
    /// Byte offset of the first cluster the bitmap describes.
    pub start: u64,
    pub cluster_count: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Overlap {
    None,
    Some,
    /// The start of the file, or all of it, now belongs to a live file.
    Start,
}

impl Allocation {
    /// Clusters outside the bitmap count as used: nothing there can be trusted.
    pub fn is_used(&self, cluster: u64) -> bool {
        cluster >= self.cluster_count
            || self.bitmap.get(index(cluster / 8)).is_none_or(|byte| byte >> (cluster % 8) & 1 == 1)
    }

    pub fn overlap(&self, extents: &[Extent]) -> Overlap {
        let mut first = true;
        for extent in extents {
            let Some(offset) = extent.offset else { continue };
            let Some(relative) = offset.checked_sub(self.start) else {
                return Overlap::Start;
            };
            let clusters = relative / self.cluster_size
                ..(relative + extent.length).div_ceil(self.cluster_size);
            for cluster in clusters {
                if self.is_used(cluster) {
                    return if first { Overlap::Start } else { Overlap::Some };
                }
                first = false;
            }
        }
        Overlap::None
    }

    /// Byte ranges not used by live files.
    pub fn free_ranges(&self) -> Vec<Range<u64>> {
        let mut ranges = Vec::new();
        let mut free_since = None;
        let mut cluster = 0;
        while cluster < self.cluster_count {
            let byte = self.bitmap.get(index(cluster / 8)).copied().unwrap_or(0xFF);
            let whole_byte = cluster % 8 == 0 && cluster + 8 <= self.cluster_count;
            // Whole-byte steps keep multi-terabyte bitmaps fast.
            let step = if whole_byte && (byte == 0 || byte == 0xFF) { 8 } else { 1 };
            if self.is_used(cluster) {
                if let Some(start) = free_since.take() {
                    ranges.push(self.byte_range(start, cluster));
                }
            } else {
                free_since.get_or_insert(cluster);
            }
            cluster += step;
        }
        if let Some(start) = free_since {
            ranges.push(self.byte_range(start, self.cluster_count));
        }
        ranges
    }

    fn byte_range(&self, from: u64, to: u64) -> Range<u64> {
        self.start + from * self.cluster_size..self.start + to * self.cluster_size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allocation() -> Allocation {
        // Used clusters: 0, 1, 8 to 15, 18. Clusters 19 and up do not exist.
        Allocation {
            bitmap: vec![0b11, 0xFF, 0b100],
            cluster_size: 10,
            start: 100,
            cluster_count: 19,
        }
    }

    #[test]
    fn free_ranges_merge_neighbours_and_stop_at_the_last_cluster() {
        assert_eq!(allocation().free_ranges(), [120..180, 260..280]);
    }

    #[test]
    fn overlap_tells_a_lost_start_from_a_lost_middle() {
        let extent = |offset, length| Extent { offset: Some(offset), length };
        assert_eq!(allocation().overlap(&[extent(120, 60)]), Overlap::None);
        assert_eq!(allocation().overlap(&[extent(120, 61)]), Overlap::Some);
        assert_eq!(allocation().overlap(&[extent(110, 20)]), Overlap::Start);
        assert_eq!(allocation().overlap(&[extent(50, 10)]), Overlap::Start);
        assert_eq!(allocation().overlap(&[extent(270, 100)]), Overlap::Some);
    }
}
