//! A snapshot for one batch of ID assignments. The registry can change between
//! batches, and wheel linking edits it while still consulting the same snapshot.
use std::ops::Range;

const CHUNK: usize = 4096;

#[derive(Default)]
pub(super) struct IdSnapshot {
    bytes: Vec<u8>,
    ranges: Vec<Range<usize>>,
    // One bit per three-byte sequence (2 MiB), shared by all candidate IDs.
    // Stale bits are harmless because only an exact match can reject an ID.
    seen: Vec<u64>,
}

fn bit(bytes: &[u8]) -> (usize, u64) {
    let key = bytes[0] as usize | (bytes[1] as usize) << 8 | (bytes[2] as usize) << 16;
    (key / 64, 1 << (key % 64))
}

fn index(seen: &mut [u64], bytes: &[u8]) {
    for triple in bytes.windows(3) {
        let (word, mask) = bit(triple);
        seen[word] |= mask;
    }
}

impl IdSnapshot {
    pub(super) fn refresh(&mut self, blocks: &[(u32, Vec<u8>)]) {
        self.seen.resize((1 << 24) / 64, 0);
        // Compare against the previous snapshot before reusing its storage.
        // Include two bytes of overlap so an edit also covers triples that
        // start just before the changed chunk.
        for (i, (_, block)) in blocks.iter().enumerate() {
            let old = self
                .ranges
                .get(i)
                .map(|r| &self.bytes[r.clone()])
                .unwrap_or_default();
            for start in (0..block.len()).step_by(CHUNK) {
                let range = start.saturating_sub(2)..block.len().min(start + CHUNK);
                let chunk = &block[range.clone()];
                if old.get(range) != Some(chunk) {
                    index(&mut self.seen, chunk);
                }
            }
        }

        self.bytes.clear();
        self.ranges.clear();
        self.bytes
            .reserve(blocks.iter().map(|(_, b)| b.len()).sum());
        for (_, block) in blocks {
            let start = self.bytes.len();
            self.bytes.extend_from_slice(block);
            let end = self.bytes.len();
            self.ranges.push(start..end);
            // A sequence can straddle two or even three blocks.
            index(
                &mut self.seen,
                &self.bytes[start.saturating_sub(2)..end.min(start + 2)],
            );
        }
    }

    pub(super) fn contains(&self, id: u32) -> bool {
        if self.bytes.len() < 4 {
            return false;
        }
        // Every occurrence must contain both overlapping triples.
        let bytes = id.to_le_bytes();
        bytes.windows(3).all(|triple| {
            let (word, mask) = bit(triple);
            self.seen[word] & mask != 0
        }) && memchr::memmem::find(&self.bytes, &bytes).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_the_batch_snapshot_and_confirms_possible_matches() {
        let mut ids = IdSnapshot::default();
        let mut blocks = vec![(0, vec![1, 2, 3, 0, 2, 3, 4])];
        let key = u32::from_le_bytes([1, 2, 3, 4]);
        ids.refresh(&blocks);
        // Both triples occur, but the full ID does not.
        assert!(!ids.contains(key));
        blocks[0].1[3] = 4;
        assert!(!ids.contains(key));
        ids.refresh(&blocks);
        assert!(ids.contains(key));
        blocks[0].1[3] = 0;
        assert!(ids.contains(key));
        ids.refresh(&blocks);
        assert!(!ids.contains(key));
    }

    #[test]
    fn detects_edits_on_either_side_of_a_chunk_boundary() {
        let mut ids = IdSnapshot::default();
        let mut blocks = vec![(0, vec![0; CHUNK * 2])];
        ids.refresh(&blocks);
        for i in CHUNK - 2..CHUNK + 2 {
            blocks[0].1[i] = 255;
            ids.refresh(&blocks);
            let key = u32::from_le_bytes(blocks[0].1[CHUNK - 2..CHUNK + 2].try_into().unwrap());
            assert!(ids.contains(key));
        }
    }

    #[test]
    fn matches_flat_search_across_block_edits() {
        let mut ids = IdSnapshot::default();
        let mut probes = vec![[0; 4], [255; 4]];
        let mut check = |blocks: &[(u32, Vec<u8>)]| {
            ids.refresh(blocks);
            let flat: Vec<u8> = blocks.iter().flat_map(|(_, b)| b.iter().copied()).collect();
            probes.extend(flat.windows(4).map(|w| <[u8; 4]>::try_from(w).unwrap()));
            for &bytes in &probes {
                assert_eq!(
                    ids.contains(u32::from_le_bytes(bytes)),
                    memchr::memmem::find(&flat, &bytes).is_some(),
                    "{bytes:?}"
                );
            }
        };
        let mut blocks = vec![
            (0, vec![255, 1]),
            (1, vec![]),
            (2, vec![2]),
            (3, vec![3]),
            (4, vec![4, 5, 6, 7]),
        ];
        check(&blocks);
        blocks[0].1.extend([128, 255, 0, 4]);
        check(&blocks);
        blocks[0].1.truncate(1);
        blocks[2].1[0] = 63;
        blocks.push((5, vec![8, 9]));
        check(&blocks);
        blocks.swap(0, 4);
        check(&blocks);
        check(&[]);
    }
}
