//! Protection across frames.
//!
//! Frames are collected into groups. For every byte position, the bytes of
//! the group's data frames form the data of one Reed-Solomon codeword whose
//! parity bytes go into the group's parity frames. Any `parity` frames of a
//! group can then be lost and rebuilt from the rest.

use core::fmt;

use pellicula_fec::{MAX_CODEWORD, ReedSolomon};

/// Why a group could not be encoded or rebuilt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GroupError {
    /// Frame counts or lengths do not form a valid group.
    InvalidShape,
    /// More frames are missing than there are parity frames.
    TooManyMissing {
        /// Frames missing from the group.
        missing: usize,
        /// Parity frames the group has.
        parity: usize,
    },
}

impl fmt::Display for GroupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidShape => f.write_str("frames do not form a valid group"),
            Self::TooManyMissing { missing, parity } => {
                write!(f, "{missing} frames of a group are missing, only {parity} can be rebuilt")
            }
        }
    }
}

impl core::error::Error for GroupError {}

/// Compute `parity` parity frames for the given data frames.
///
/// # Errors
///
/// [`GroupError::InvalidShape`] if there are no data frames, the frames
/// differ in length, or the group would exceed 255 frames.
pub fn parity_frames(data: &[Vec<u8>], parity: usize) -> Result<Vec<Vec<u8>>, GroupError> {
    let len = data.first().map(Vec::len).ok_or(GroupError::InvalidShape)?;
    if data.iter().any(|f| f.len() != len) || data.len() + parity > MAX_CODEWORD {
        return Err(GroupError::InvalidShape);
    }
    if parity == 0 {
        return Ok(Vec::new());
    }
    let rs = ReedSolomon::new(parity).map_err(|_| GroupError::InvalidShape)?;
    let mut out = vec![vec![0u8; len]; parity];
    let mut column = vec![0u8; data.len()];
    let mut check = vec![0u8; parity];
    for pos in 0..len {
        for (c, frame) in column.iter_mut().zip(data) {
            *c = frame[pos];
        }
        rs.encode(&column, &mut check).map_err(|_| GroupError::InvalidShape)?;
        for (frame, &byte) in out.iter_mut().zip(&check) {
            frame[pos] = byte;
        }
    }
    Ok(out)
}

/// Rebuild the missing data frames of a group in place.
///
/// `frames` holds the group in order, data frames first, with `None` for
/// frames that were lost. On success the first `data` entries are all
/// `Some`. Parity frames are not rebuilt.
///
/// # Errors
///
/// - [`GroupError::InvalidShape`] if the counts or lengths are inconsistent.
/// - [`GroupError::TooManyMissing`] if more frames are missing than the group
///   has parity frames. Nothing is modified.
pub fn rebuild(
    frames: &mut [Option<Vec<u8>>],
    data: usize,
    frame_len: usize,
) -> Result<(), GroupError> {
    let total = frames.len();
    if data == 0 || data > total || total > MAX_CODEWORD {
        return Err(GroupError::InvalidShape);
    }
    if frames.iter().flatten().any(|f| f.len() != frame_len) {
        return Err(GroupError::InvalidShape);
    }
    let parity = total - data;
    let missing: Vec<usize> =
        frames.iter().enumerate().filter_map(|(i, f)| f.is_none().then_some(i)).collect();
    if missing.iter().all(|&i| i >= data) {
        return Ok(());
    }
    if missing.len() > parity {
        return Err(GroupError::TooManyMissing { missing: missing.len(), parity });
    }
    let rs = ReedSolomon::new(parity).map_err(|_| GroupError::InvalidShape)?;

    let lost_data: Vec<usize> = missing.iter().copied().filter(|&i| i < data).collect();
    let mut rebuilt = vec![vec![0u8; frame_len]; lost_data.len()];
    let mut column = vec![0u8; total];
    for pos in 0..frame_len {
        for (c, frame) in column.iter_mut().zip(frames.iter()) {
            *c = frame.as_ref().map_or(0, |f| f[pos]);
        }
        rs.decode(&mut column, &missing)
            .map_err(|_| GroupError::TooManyMissing { missing: missing.len(), parity })?;
        for (frame, &i) in rebuilt.iter_mut().zip(&lost_data) {
            frame[pos] = column[i];
        }
    }
    for (frame, i) in rebuilt.into_iter().zip(lost_data) {
        frames[i] = Some(frame);
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::as_conversions)]
mod tests {
    use super::*;

    fn group(data: usize, parity: usize, len: usize) -> (Vec<Vec<u8>>, Vec<Option<Vec<u8>>>) {
        let frames: Vec<Vec<u8>> = (0..data)
            .map(|f| (0..len).map(|i| (f * 131 + i * 17 + (i * f) / 3) as u8).collect())
            .collect();
        let check = parity_frames(&frames, parity).unwrap();
        let all = frames.iter().cloned().chain(check).map(Some).collect();
        (frames, all)
    }

    #[test]
    fn fewer_losses_than_parity_are_rebuilt_too() {
        let (frames, mut all) = group(6, 4, 50);
        all[2] = None;
        rebuild(&mut all, 6, 50).unwrap();
        assert_eq!(all[2].as_deref(), Some(&frames[2][..]));
    }

    #[test]
    fn a_lost_parity_frame_is_not_mistaken_for_data() {
        // The first parity frame sits right after the last data frame.
        let (frames, mut all) = group(6, 4, 50);
        all[5] = None;
        all[6] = None;
        rebuild(&mut all, 6, 50).unwrap();
        for (frame, original) in all.iter().zip(&frames) {
            assert_eq!(frame.as_deref(), Some(&original[..]));
        }
        // Only data is rebuilt; nobody needs the lost parity frame again.
        assert!(all[6].is_none());
    }

    #[test]
    fn errors_describe_themselves() {
        let many = GroupError::TooManyMissing { missing: 5, parity: 4 }.to_string();
        assert!(many.contains('5') && many.contains('4'), "{many}");
        assert!(GroupError::InvalidShape.to_string().len() > 10);
        assert_ne!(many, GroupError::InvalidShape.to_string());
    }

    #[test]
    fn rebuilds_any_loss_up_to_the_parity_count() {
        let (data, mut all) = group(20, 6, 97);
        for i in [0, 3, 7, 19, 21, 25] {
            all[i] = None;
        }
        rebuild(&mut all, 20, 97).unwrap();
        for (want, got) in data.iter().zip(&all) {
            assert_eq!(got.as_ref(), Some(want));
        }
    }

    #[test]
    fn one_loss_too_many_is_reported_and_changes_nothing() {
        let (_, mut all) = group(20, 6, 50);
        for slot in all.iter_mut().take(7) {
            *slot = None;
        }
        let before = all.clone();
        assert_eq!(
            rebuild(&mut all, 20, 50),
            Err(GroupError::TooManyMissing { missing: 7, parity: 6 })
        );
        assert_eq!(all, before);
    }

    #[test]
    fn lost_parity_alone_needs_no_work() {
        let (_, mut all) = group(5, 3, 10);
        all[5] = None;
        all[6] = None;
        all[7] = None;
        rebuild(&mut all, 5, 10).unwrap();
        assert!(all[5].is_none());
    }

    #[test]
    fn largest_and_smallest_groups() {
        let (data, mut all) = group(223, 32, 8);
        for slot in all.iter_mut().step_by(8) {
            *slot = None;
        }
        rebuild(&mut all, 223, 8).unwrap();
        assert_eq!(all[0].as_ref(), Some(&data[0]));

        let (data, mut all) = group(1, 2, 4);
        all[0] = None;
        all[2] = None;
        rebuild(&mut all, 1, 4).unwrap();
        assert_eq!(all[0].as_ref(), Some(&data[0]));
    }

    #[test]
    fn no_parity_means_no_parity_frames() {
        let (_, mut all) = group(4, 0, 9);
        assert_eq!(all.len(), 4);
        rebuild(&mut all, 4, 9).unwrap();
        all[1] = None;
        assert!(rebuild(&mut all, 4, 9).is_err());
    }

    #[test]
    fn bad_shapes_are_refused() {
        assert_eq!(parity_frames(&[], 2), Err(GroupError::InvalidShape));
        assert_eq!(parity_frames(&[vec![0; 3], vec![0; 4]], 2), Err(GroupError::InvalidShape));
        assert_eq!(parity_frames(&vec![vec![0; 1]; 250], 6), Err(GroupError::InvalidShape));
        assert_eq!(rebuild(&mut [], 0, 1), Err(GroupError::InvalidShape));
        assert_eq!(rebuild(&mut [Some(vec![0; 2])], 2, 2), Err(GroupError::InvalidShape));
        assert_eq!(rebuild(&mut [Some(vec![0; 2]), None], 1, 3), Err(GroupError::InvalidShape));
    }
}
