//! Which frames of a format 2 stream are gone, and which data cannot be rebuilt
//! (FORMAT-2.md, chapter 7).

use pellicula_format::layout2::Plan;

/// The losses of a stream, from which of its body frames were read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LossMap {
    /// Body frames of the stream.
    pub body_frames: u64,
    /// Sequence numbers of the body frames that are gone, in order.
    pub lost: Vec<u64>,
    /// Data frames, by their index in the file, that cannot be rebuilt, in order.
    pub unrecoverable: Vec<u64>,
    /// Most frames missing from any one group, data and parity together.
    pub worst_group_missing: u64,
}

/// Find the lost frames. `good(seq)` tells whether body frame `seq` was read. The first
/// `copy_covers` data frames can be supplied by the header copy (0 if it cannot be read).
#[must_use]
pub fn loss_map(plan: &Plan, good: impl Fn(u64) -> bool, copy_covers: u64) -> LossMap {
    let mut map = LossMap { body_frames: plan.total_frames(), ..LossMap::default() };
    for index in 0..plan.superblocks() {
        let Some(sb) = plan.superblock(index) else { break };
        for seq in sb.first_seq..sb.first_seq + sb.len(plan.m()) {
            if !good(seq) {
                map.lost.push(seq);
            }
        }
        for lane in 0..sb.e {
            let data_len = plan.group_data_len(&sb, lane);
            let data = (0..data_len).map(|idx| (sb.first_seq + lane + idx * sb.e, true));
            let parity = (0..plan.m()).map(|row| (plan.parity_seq(&sb, lane, row), false));
            let missing = data.clone().chain(parity).filter(|&(seq, _)| !good(seq)).count();
            let missing = u64::try_from(missing).unwrap_or(u64::MAX);
            map.worst_group_missing = map.worst_group_missing.max(missing);
            if missing > plan.m() {
                for (seq, _) in data.filter(|&(seq, _)| !good(seq)) {
                    let file_index = sb.first_data + (seq - sb.first_seq);
                    if file_index >= copy_covers {
                        map.unrecoverable.push(file_index);
                    }
                }
            }
        }
    }
    map.unrecoverable.sort_unstable();
    map
}
