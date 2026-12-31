use crate::bytes::{index, u32_le};
use crate::content::Extent;

/// The numbered cluster area shared by FAT32 and exFAT; numbering starts at 2.
pub struct ClusterHeap {
    pub start: u64,
    pub cluster_size: u64,
    pub count: u32,
    pub table: Vec<u8>,
    pub entry_mask: u32,
}

impl ClusterHeap {
    pub fn contains(&self, cluster: u32) -> bool {
        cluster >= 2 && cluster - 2 < self.count
    }

    pub fn offset(&self, cluster: u32) -> Option<u64> {
        self.contains(cluster).then(|| self.start + u64::from(cluster - 2) * self.cluster_size)
    }

    pub fn table_entry(&self, cluster: u32) -> u32 {
        u32_le(&self.table, index(u64::from(cluster) * 4)).unwrap_or(0) & self.entry_mask
    }

    /// Follows the table from `first`, up to a cluster already met.
    pub fn chain(&self, first: u32, max_length: u64) -> Vec<Extent> {
        let mut extents: Vec<Extent> = Vec::new();
        let mut cluster = first;
        let mut length = 0;
        let mut visited = vec![0_u8; index(u64::from(self.count).div_ceil(8))];
        while length < max_length
            && let Some(offset) = self.offset(cluster)
        {
            let position = cluster - 2;
            let (byte, bit) = (&mut visited[index(u64::from(position / 8))], 1 << (position % 8));
            if *byte & bit != 0 {
                break;
            }
            *byte |= bit;
            match extents.last_mut() {
                Some(last) if last.offset.map(|start| start + last.length) == Some(offset) => {
                    last.length += self.cluster_size;
                }
                _ => extents.push(Extent { offset: Some(offset), length: self.cluster_size }),
            }
            length += self.cluster_size;
            cluster = self.table_entry(cluster);
        }
        extents
    }

    /// `length` bytes from `first`, cut at the end of the volume.
    pub fn contiguous(&self, first: u32, length: u64) -> Vec<Extent> {
        let Some(offset) = self.offset(first) else {
            return Vec::new();
        };
        let end = self.start + u64::from(self.count) * self.cluster_size;
        vec![Extent { offset: Some(offset), length: length.min(end - offset) }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heap(entries: &[u32]) -> ClusterHeap {
        ClusterHeap {
            start: 1000,
            cluster_size: 100,
            count: 6,
            table: entries.iter().flat_map(|entry| entry.to_le_bytes()).collect(),
            entry_mask: 0x0FFF_FFFF,
        }
    }

    #[test]
    fn chain_merges_neighbours_and_splits_fragments() {
        let heap = heap(&[0, 0, 3, 6, 0, 0, 0x0FFF_FFFF]);
        let expected = [
            Extent { offset: Some(1000), length: 200 },
            Extent { offset: Some(1400), length: 100 },
        ];
        assert_eq!(heap.chain(2, 10_000), expected);
    }

    #[test]
    fn chain_with_a_cycle_holds_each_cluster_once() {
        let expected = [
            Extent { offset: Some(1000), length: 200 },
            Extent { offset: Some(1400), length: 100 },
        ];
        assert_eq!(heap(&[0, 0, 3, 6, 0, 0, 3]).chain(2, u64::MAX), expected);
    }

    #[test]
    fn contiguous_is_cut_at_the_end_of_the_volume() {
        let heap = heap(&[]);
        assert_eq!(heap.contiguous(7, 500), [Extent { offset: Some(1500), length: 100 }]);
        assert_eq!(heap.contiguous(8, 500), []);
        assert_eq!(heap.contiguous(1, 500), []);
    }
}
