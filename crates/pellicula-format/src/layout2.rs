//! Where every frame of a format 2 stream sits (FORMAT-2.md, chapter 4).
//!
//! Data frames are cut into superblocks of `Q = D * k`. A superblock holds its
//! `r` data frames in file order, then its parity frames. Group `g` of a
//! superblock with `e` groups is the data frames at positions `i` with
//! `i mod e = g`, plus its `m` parity frames; parity frame `j` (position
//! `r + j`) belongs to group `(r + j) mod e` as its row `j div e`.

/// The shape of one stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    k: u64,
    m: u64,
    depth: u64,
    data_frames: u64,
}

/// One superblock of a [`Plan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Superblock {
    /// Index of the superblock.
    pub index: u64,
    /// Sequence number of its first frame.
    pub first_seq: u64,
    /// Index of its first data frame in the file.
    pub first_data: u64,
    /// Data frames it holds.
    pub r: u64,
    /// Groups it holds.
    pub e: u64,
}

impl Superblock {
    /// Frames of the superblock, data and parity.
    #[must_use]
    pub fn len(&self, m: u64) -> u64 {
        self.r + m * self.e
    }

    /// A superblock always holds at least one data frame.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.r == 0
    }
}

/// What a body frame is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Data frame `n` of the file.
    Data {
        /// Index in the file.
        n: u64,
        /// Superblock.
        sb: u64,
        /// Group in the superblock.
        g: u64,
        /// Index in the group.
        j: u64,
    },
    /// Parity row `t` of group `g` in superblock `sb`.
    Parity {
        /// Superblock.
        sb: u64,
        /// Group in the superblock.
        g: u64,
        /// Parity row.
        t: u64,
    },
}

impl Plan {
    /// A plan for `data_frames` data frames (at least 1), or `None` when the
    /// numbers break the format: `k`, `m` 1 to 254 with `k + m` at most 255,
    /// `depth` 1, 7, 11 or 13.
    #[must_use]
    pub fn new(k: u8, m: u8, depth: u8, data_frames: u64) -> Option<Self> {
        let ok = (1..=254).contains(&k)
            && (1..=254).contains(&m)
            && u16::from(k) + u16::from(m) <= 255
            && matches!(depth, 1 | 7 | 11 | 13)
            && data_frames >= 1;
        ok.then(|| Self { k: u64::from(k), m: u64::from(m), depth: u64::from(depth), data_frames })
    }

    /// Data frames of a full group.
    #[must_use]
    pub fn k(&self) -> u64 {
        self.k
    }

    /// Parity frames per group.
    #[must_use]
    pub fn m(&self) -> u64 {
        self.m
    }

    /// Groups of a full superblock.
    #[must_use]
    pub fn depth(&self) -> u64 {
        self.depth
    }

    /// Data frames in the whole stream.
    #[must_use]
    pub fn data_frames(&self) -> u64 {
        self.data_frames
    }

    /// Data frames of a full superblock.
    #[must_use]
    pub fn q(&self) -> u64 {
        self.depth * self.k
    }

    /// Groups of a superblock with `r` data frames (FORMAT-2.md, chapter 4).
    ///
    /// One group when `r <= k`, `r` groups when `r < 7`. Otherwise the groups are 7, 11 or 13:
    /// the largest that is at most `min(D, r)` in a stream that has a full superblock, and in
    /// a shorter stream the smallest that is at least `ceil(r / k)` (the largest that fits
    /// if none). None of them has a factor in common with a frame rate (2, 3 and 5), so a
    /// site that drops every tenth frame spreads the loss over all groups.
    #[must_use]
    pub fn groups_in(&self, r: u64) -> u64 {
        if r <= self.k {
            return 1;
        }
        if r < 7 {
            return r;
        }
        let fit = [13, 11, 7].into_iter().find(|&x| x <= self.depth.min(r)).unwrap_or(1);
        if self.data_frames >= self.q() {
            return fit;
        }
        let c = r.div_ceil(self.k);
        [7, 11, 13].into_iter().find(|&x| x >= c && x <= fit).unwrap_or(fit)
    }

    /// Number of superblocks.
    #[must_use]
    pub fn superblocks(&self) -> u64 {
        self.data_frames.div_ceil(self.q())
    }

    /// Superblock `b`, if the stream has one.
    #[must_use]
    pub fn superblock(&self, b: u64) -> Option<Superblock> {
        if b >= self.superblocks() {
            return None;
        }
        let q = self.q();
        let first_data = b * q;
        let r = q.min(self.data_frames - first_data);
        Some(Superblock {
            index: b,
            first_seq: b * (q + self.depth * self.m),
            first_data,
            r,
            e: self.groups_in(r),
        })
    }

    /// Body frames of the stream (`T`), without the header copy.
    #[must_use]
    pub fn total_frames(&self) -> u64 {
        self.superblock(self.superblocks() - 1).map_or(0, |last| last.first_seq + last.len(self.m))
    }

    /// Where data frame `n` lies, as `(superblock, group, index in group, sequence)`.
    #[must_use]
    pub fn locate_data(&self, n: u64) -> Option<(Superblock, u64, u64, u64)> {
        let sb = self.superblock(n / self.q())?;
        let i = n - sb.first_data;
        Some((sb, i % sb.e, i / sb.e, sb.first_seq + i))
    }

    /// What the body frame with this sequence number is, or `None` past the end.
    #[must_use]
    pub fn role(&self, seq: u64) -> Option<Role> {
        let span = self.q() + self.depth * self.m;
        let sb = self.superblock(seq / span)?;
        let off = seq - sb.first_seq;
        if off < sb.r {
            return Some(Role::Data {
                n: sb.first_data + off,
                sb: sb.index,
                g: off % sb.e,
                j: off / sb.e,
            });
        }
        let p = off - sb.r;
        let t = p / sb.e;
        (t < self.m).then_some(Role::Parity { sb: sb.index, g: (sb.r + p) % sb.e, t })
    }

    /// Sequence number of parity row `t` of group `g` in `sb`.
    #[must_use]
    pub fn parity_seq(&self, sb: &Superblock, g: u64, t: u64) -> u64 {
        sb.first_seq + sb.r + t * sb.e + (g + sb.e - sb.r % sb.e) % sb.e
    }

    /// Data frames of group `g` in `sb`: how many, in the group.
    #[must_use]
    pub fn group_data_len(&self, sb: &Superblock, g: u64) -> u64 {
        (sb.r - g).div_ceil(sb.e)
    }

    /// Frames in the header copy: `kh + 8`, where `kh = ceil((H + 16) / P)`.
    #[must_use]
    pub fn header_copy_frames(header_len: u64, payload: u64) -> u64 {
        (header_len + 16).div_ceil(payload) + 8
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// (N, groups per superblock, total frames) from research/format2/vectors.json,
    /// `layout_d11`: k = 3, m = 2, D = 11.
    const D11: [(u64, &[u64], u64); 11] = [
        (1, &[1], 3),
        (3, &[1], 5),
        (4, &[4], 12),
        (10, &[7], 24),
        (33, &[11], 55),
        (34, &[11, 1], 58),
        (43, &[11, 7], 79),
        (44, &[11, 11], 88),
        (66, &[11, 11], 110),
        (70, &[11, 11, 4], 122),
        (71, &[11, 11, 5], 125),
    ];

    #[test]
    fn matches_the_vectors() {
        for (n, groups, total) in D11 {
            let plan = Plan::new(3, 2, 11, n).unwrap();
            let got: Vec<u64> =
                (0..plan.superblocks()).map(|b| plan.superblock(b).unwrap().e).collect();
            assert_eq!(got, groups, "N={n}");
            assert_eq!(plan.total_frames(), total, "N={n}");
        }
        // vector 4 of the document: 25 data frames, k = 3, m = 2, D = 7
        let plan = Plan::new(3, 2, 7, 25).unwrap();
        assert_eq!(plan.total_frames(), 47);
        assert_eq!(plan.role(21), Some(Role::Parity { sb: 0, g: 0, t: 0 }));
        assert_eq!(plan.role(34), Some(Role::Parity { sb: 0, g: 6, t: 1 }));
        assert_eq!(plan.role(35), Some(Role::Data { n: 21, sb: 1, g: 0, j: 0 }));
        // superblock 1 has r = 4 data frames and e = 4 groups: the round robin goes on
        let sb1 = plan.superblock(1).unwrap();
        assert_eq!(sb1.e, 4);
        for (seq, g, t) in [(39, 0, 0), (40, 1, 0), (43, 0, 1), (46, 3, 1)] {
            assert_eq!(plan.role(seq), Some(Role::Parity { sb: 1, g, t }));
            assert_eq!(plan.parity_seq(&sb1, g, t), seq);
        }
        // every group of superblock 1 has one data frame
        assert_eq!((0..4).map(|g| plan.group_data_len(&sb1, g)).collect::<Vec<_>>(), [1; 4]);
    }

    #[test]
    fn last_data_frame_of_the_vectors() {
        // locate_last_data_frame in the vectors: (sb, i, g, j, seq)
        let cases = [
            (34u64, (1, 0, 0, 0, 55)),
            (43, (1, 9, 2, 1, 64)),
            (44, (1, 10, 10, 0, 65)),
            (10, (0, 9, 2, 1, 9)),
        ];
        for (n, (sb, i, g, j, seq)) in cases {
            let plan = Plan::new(3, 2, 11, n).unwrap();
            let (s, gg, jj, ss) = plan.locate_data(n - 1).unwrap();
            assert_eq!((s.index, (n - 1) - s.first_data, gg, jj, ss), (sb, i, g, j, seq), "N={n}");
        }
    }

    #[test]
    fn every_sequence_has_one_role_and_it_round_trips() {
        for (k, m, d) in [(3u8, 2u8, 11u8), (3, 2, 7), (2, 1, 13), (5, 3, 7), (1, 1, 1), (4, 2, 13)]
        {
            for n in 1..=(u64::from(k) * u64::from(d) * 3 + 7) {
                let plan = Plan::new(k, m, d, n).unwrap();
                let total = plan.total_frames();
                let (mut data, mut parity) = (0, 0);
                for seq in 0..total {
                    match plan.role(seq).unwrap() {
                        Role::Data { n: dn, sb, g, j } => {
                            let (s, gg, jj, ss) = plan.locate_data(dn).unwrap();
                            assert_eq!((s.index, gg, jj, ss), (sb, g, j, seq));
                            assert!(j < plan.group_data_len(&s, g));
                            assert!(j < plan.k());
                            data += 1;
                        }
                        Role::Parity { sb, g, t } => {
                            let s = plan.superblock(sb).unwrap();
                            assert_eq!(plan.parity_seq(&s, g, t), seq);
                            parity += 1;
                        }
                    }
                }
                assert_eq!(plan.role(total), None);
                assert_eq!(data, n);
                assert_eq!(
                    parity,
                    (0..plan.superblocks())
                        .map(|b| plan.superblock(b).unwrap().e * plan.m())
                        .sum::<u64>()
                );
            }
        }
    }

    #[test]
    fn small_streams_use_the_fewest_groups_that_are_safe() {
        // 100 KB at profile 8 is 30 data frames: one group
        assert_eq!(Plan::new(223, 32, 11, 30).unwrap().superblock(0).unwrap().e, 1);
        // 224 frames do not fit one group: 7 groups, the fewest that is safe
        assert_eq!(Plan::new(223, 32, 11, 224).unwrap().superblock(0).unwrap().e, 7);
        // 374 frames: c = 2, still 7 groups; 1,600 frames: c = 8, so 11
        assert_eq!(Plan::new(223, 32, 11, 374).unwrap().superblock(0).unwrap().e, 7);
        assert_eq!(Plan::new(223, 32, 11, 1_600).unwrap().superblock(0).unwrap().e, 11);
        // fewer than 7 frames in a stream that is longer than a group: one group for each
        assert_eq!(Plan::new(3, 2, 11, 4).unwrap().superblock(0).unwrap().e, 4);
        // a full superblock has D groups, and one frame more starts a new one
        let q = 223 * 11;
        assert_eq!(Plan::new(223, 32, 11, q).unwrap().superblock(0).unwrap().e, 11);
        let plan = Plan::new(223, 32, 11, q + 1).unwrap();
        assert_eq!((plan.superblock(0).unwrap().e, plan.superblock(1).unwrap().e), (11, 1));
        // a last superblock of a long stream: 1 group up to k frames, then the largest of 7, 11, 13
        let plan = Plan::new(3, 2, 13, 39 + 10).unwrap();
        assert_eq!((plan.superblock(0).unwrap().e, plan.superblock(1).unwrap().e), (13, 7));
        let plan = Plan::new(223, 32, 13, 223 * 13 + 224).unwrap();
        assert_eq!((plan.superblock(0).unwrap().e, plan.superblock(1).unwrap().e), (13, 13));
        let plan = Plan::new(223, 32, 11, q + 223).unwrap();
        assert_eq!(plan.superblock(1).unwrap().e, 1);
    }

    #[test]
    fn no_group_count_shares_a_factor_with_a_frame_rate() {
        // the cause of the change: a site that drops every 10th or 15th frame must not drop a
        // whole group, so e is 1, a count below 7, or 7, 11 or 13
        for d in [1u8, 7, 11, 13] {
            for n in 1..=3_000 {
                let plan = Plan::new(23, 4, d, n).unwrap();
                for b in 0..plan.superblocks() {
                    let sb = plan.superblock(b).unwrap();
                    assert!(
                        matches!(sb.e, 1 | 7 | 11 | 13) || (sb.e < 7 && sb.e == sb.r),
                        "N={n} D={d} sb={b} r={} e={}",
                        sb.r,
                        sb.e
                    );
                    assert!(sb.e <= u64::from(d) && sb.e <= sb.r);
                }
            }
        }
    }

    #[test]
    fn refuses_impossible_shapes() {
        assert!(Plan::new(0, 1, 1, 1).is_none());
        assert!(Plan::new(1, 0, 1, 1).is_none());
        assert!(Plan::new(255, 1, 1, 1).is_none());
        assert!(Plan::new(200, 56, 1, 1).is_none());
        assert!(Plan::new(3, 2, 0, 1).is_none());
        for depth in [2, 3, 4, 5, 6, 8, 9, 10, 12, 14, 15, 16, 17] {
            assert!(Plan::new(3, 2, depth, 1).is_none(), "depth {depth}");
        }
        assert!(Plan::new(3, 2, 11, 0).is_none());
        assert!(Plan::new(223, 32, 13, u64::MAX / 2).is_some());
    }
    /// A hole of `e * m` consecutive frames inside a superblock takes at most
    /// `m` frames from every group, for every size of the last superblock.
    #[test]
    fn a_hole_of_e_times_m_frames_costs_every_group_at_most_m() {
        let mut checked = 0u32;
        for depth in [1u8, 7, 11, 13] {
            for (k, m) in [(2u8, 1u8), (3, 2), (2, 3), (3, 8)] {
                let q = u64::from(depth) * u64::from(k);
                for n in 1..=(3 * q + 2 * u64::from(depth) + 3) {
                    let plan = Plan::new(k, m, depth, n).unwrap();
                    for b in 0..plan.superblocks() {
                        let sb = plan.superblock(b).unwrap();
                        let (e, len) = (sb.e, sb.len(u64::from(m)));
                        assert_eq!(len, sb.r + e * u64::from(m));
                        let who = |off: u64| match plan.role(sb.first_seq + off).unwrap() {
                            Role::Data { g, .. } | Role::Parity { g, .. } => g,
                        };
                        // every group has exactly m parity frames, rows 0..m once
                        let mut rows = vec![0u64; usize::try_from(e * u64::from(m)).unwrap()];
                        for off in sb.r..len {
                            if let Some(Role::Parity { g, t, .. }) = plan.role(sb.first_seq + off) {
                                rows[usize::try_from(g * u64::from(m) + t).unwrap()] += 1;
                            }
                        }
                        assert!(rows.iter().all(|&c| c == 1), "n={n} k={k} m={m} d={depth}");
                        let w = e * u64::from(m);
                        for start in 0..len {
                            let mut hit = vec![0u64; usize::try_from(e).unwrap()];
                            for off in start..len.min(start + w) {
                                hit[usize::try_from(who(off)).unwrap()] += 1;
                            }
                            assert!(
                                hit.iter().all(|&c| c <= u64::from(m)),
                                "n={n} k={k} m={m} d={depth} sb={b} start={start}"
                            );
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(checked > 10_000, "{checked}");
    }
}
