//! Format 2 frames: write, damage, read back.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::as_conversions
)]

use std::io::{Read, Seek, SeekFrom};

use pellicula_codec::{
    Encoder2, Layout, MemorySource, Params2, Reader2, Salvage2, SalvageStop, StreamInfo,
    VideoSource, probe_head, probe_tail,
};
use pellicula_format::header2::{Header2, Kind};
use pellicula_format::layout2::Plan;

const PROFILE: u8 = 16;

fn params(k: u8, m: u8, depth: u8) -> Params2 {
    Params2 {
        layout: Layout::from_profile(PROFILE).unwrap(),
        k,
        m,
        depth,
        hold: 1,
        volume: 0,
        stream_id: [7; 8],
    }
}

fn data(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
        .collect()
}

/// All frames as (header, payload): body frames by sequence, and the header copy.
fn write(bytes: &[u8], p: Params2) -> (Vec<Header2>, Vec<Vec<u8>>) {
    let mut enc = Encoder2::new(bytes, p).unwrap();
    let (mut headers, mut payloads) = (Vec::new(), Vec::new());
    while let Some((h, pl)) = enc.next_planned().unwrap() {
        headers.push(h);
        payloads.push(pl);
    }
    (headers, payloads)
}

fn info_of(p: Params2, headers: &[Header2], payloads: &[Vec<u8>], len: u64) -> StreamInfo {
    let copy: Vec<Option<Vec<u8>>> = headers
        .iter()
        .zip(payloads)
        .filter(|(h, _)| h.kind == Kind::HeaderCopy)
        .map(|(_, pl)| Some(pl.clone()))
        .collect();
    StreamInfo {
        layout: p.layout,
        stream_id: p.stream_id,
        k: p.k,
        m: p.m,
        depth: p.depth,
        hold: p.hold,
        stream_len: len,
        copy,
    }
}

fn body(headers: &[Header2], payloads: &[Vec<u8>]) -> Vec<Option<Vec<u8>>> {
    headers
        .iter()
        .zip(payloads)
        .filter(|(h, _)| h.kind == Kind::Body)
        .map(|(_, p)| Some(p.clone()))
        .collect()
}

fn read_all(
    info: StreamInfo,
    frames: Vec<Option<Vec<u8>>>,
    sequential: bool,
) -> std::io::Result<Vec<u8>> {
    let mut r = Reader2::new(info, MemorySource::new(frames, sequential))?;
    let mut out = Vec::new();
    r.read_to_end(&mut out)?;
    Ok(out)
}

#[test]
fn every_length_round_trips_and_the_layout_matches_the_plan() {
    let p = params(3, 2, 3);
    let payload = p.layout.payload_len();
    for len in (0..=(9 * payload * 3 + 40)).step_by(payload / 2 + 1).chain([
        0,
        1,
        9 * payload,
        9 * payload + 1,
        18 * payload,
        18 * payload + 1,
    ]) {
        let bytes = data(len, len as u32);
        let (headers, payloads) = write(&bytes, p);
        let n = (len.div_ceil(payload)).max(1) as u64;
        let plan = Plan::new(p.k, p.m, p.depth, n).unwrap();
        let bodies = body(&headers, &payloads);
        assert_eq!(bodies.len() as u64, plan.total_frames(), "len {len}");
        // the final marker is exactly on the parity frames of the last superblock and on the copy
        let last = plan.superblock(plan.superblocks() - 1).unwrap();
        for (h, _) in headers.iter().zip(&payloads) {
            let finals = h.stream_len.is_some();
            let expect = match h.kind {
                Kind::HeaderCopy => true,
                Kind::Body => u64::from(h.sequence) >= last.first_seq + last.r,
                Kind::Leader => false,
            };
            assert_eq!(finals, expect, "len {len} seq {}", h.sequence);
            if finals {
                assert_eq!(h.stream_len, Some(len as u64));
            }
        }
        let info = info_of(p, &headers, &payloads, len as u64);
        for sequential in [false, true] {
            assert_eq!(
                read_all(info.clone(), bodies.clone(), sequential).unwrap(),
                bytes,
                "len {len}"
            );
        }
    }
}

#[test]
fn losses_up_to_m_per_group_are_repaired_and_a_cut_of_d_times_m_frames_too() {
    let p = params(4, 3, 3); // Q = 12, a cut of D*m = 9 frames
    let payload = p.layout.payload_len();
    let bytes = data(12 * payload * 3 + 6 * payload + 100, 5); // the last superblock has 7 data frames and 3 groups
    let (headers, payloads) = write(&bytes, p);
    let info = info_of(p, &headers, &payloads, bytes.len() as u64);
    let bodies = body(&headers, &payloads);
    let plan = info.plan().unwrap();
    let span = (plan.q() + plan.depth() * plan.m()) as usize;
    // cuts of 9 consecutive frames at the start, the middle and the end of full superblocks
    for start in [0usize, 1, 5, span - 9, span, span + 4, 2 * span - 9 - 3, 2 * span + 2] {
        let mut hurt = bodies.clone();
        for f in hurt.iter_mut().skip(start).take(9) {
            *f = None;
        }
        for sequential in [false, true] {
            assert_eq!(
                read_all(info.clone(), hurt.clone(), sequential).unwrap(),
                bytes,
                "cut at {start}"
            );
        }
    }
    // one frame more than D*m in a row, inside a full superblock's data, is lost for good
    let mut hurt = bodies.clone();
    for f in hurt.iter_mut().skip(span + 1).take(10) {
        *f = None;
    }
    let err = read_all(info.clone(), hurt, false).unwrap_err();
    assert!(
        err.get_ref()
            .is_some_and(<dyn std::error::Error + Send + Sync>::is::<pellicula_codec::FrameLost>),
        "{err}"
    );
    // the last superblock has 3 groups of m = 3 and r = 7, not a multiple of 3: the parity frames
    // go on round robin from the data, so a hole of e*m = 9 frames is repaired wherever it lies
    let last = plan.superblock(plan.superblocks() - 1).unwrap();
    assert_eq!((last.r, last.e), (7, 3));
    let len = (last.r + last.e * plan.m()) as usize;
    let hole = (last.e * plan.m()) as usize;
    for start in 0..=len - hole {
        let mut hurt = bodies.clone();
        for f in hurt.iter_mut().skip(last.first_seq as usize + start).take(hole) {
            *f = None;
        }
        assert_eq!(
            read_all(info.clone(), hurt, false).unwrap(),
            bytes,
            "hole of {hole} at {start}"
        );
    }
    // and one frame more, from the first data frame on, costs one group 4 frames
    let mut hurt = bodies;
    for f in hurt.iter_mut().skip(last.first_seq as usize).take(hole + 1) {
        *f = None;
    }
    assert!(read_all(info, hurt, false).is_err());
}

#[test]
fn the_header_copy_gives_back_the_start_and_only_the_start() {
    let p = params(4, 3, 3);
    let payload = p.layout.payload_len();
    let bytes = data(12 * payload * 2 + 100, 6);
    let (headers, payloads) = write(&bytes, p);
    let info = info_of(p, &headers, &payloads, bytes.len() as u64);
    assert_eq!(info.copy.len(), 1 + 8);
    let mut hurt = body(&headers, &payloads);
    for f in hurt.iter_mut().take(40) {
        *f = None; // the whole first superblock and more
    }
    // frame 0 comes back from the copy; frame 1 does not
    let mut r = Reader2::new(info.clone(), MemorySource::new(hurt.clone(), false)).unwrap();
    let mut first = vec![0u8; payload];
    r.read_exact(&mut first).unwrap();
    assert_eq!(first, bytes[..payload]);
    assert_eq!(r.stats().from_copy, 1);
    let mut more = vec![0u8; 1];
    assert!(r.read_exact(&mut more).is_err());
    // reading past the hole still works: only the lost chunk is missing
    let mut r = Reader2::new(info, MemorySource::new(hurt, false)).unwrap();
    r.seek(SeekFrom::Start(24 * payload as u64)).unwrap();
    let mut rest = vec![0u8; 100];
    r.read_exact(&mut rest).unwrap();
    assert_eq!(rest, bytes[24 * payload..24 * payload + 100]);
}

#[test]
fn random_access_reads_only_what_it_needs() {
    let p = params(4, 3, 3);
    let payload = p.layout.payload_len();
    let bytes = data(12 * payload * 3, 7);
    let (headers, payloads) = write(&bytes, p);
    let info = info_of(p, &headers, &payloads, bytes.len() as u64);
    let mut r = Reader2::new(info, MemorySource::new(body(&headers, &payloads), false)).unwrap();
    r.seek(SeekFrom::Start(20 * payload as u64 + 5)).unwrap();
    let mut got = vec![0u8; 2 * payload];
    r.read_exact(&mut got).unwrap();
    assert_eq!(got, bytes[20 * payload + 5..22 * payload + 5]);
    assert_eq!(r.stats().fetched, 3);
}

#[test]
fn drawn_frames_read_back_through_the_modem_with_hold_and_loss() {
    let mut p = params(3, 2, 3);
    p.hold = 2;
    let payload = p.layout.payload_len();
    let bytes = data(9 * payload + 300, 8); // two superblocks, the second short
    let mut enc = Encoder2::new(&bytes[..], p).unwrap();
    let mut video: Vec<Vec<u8>> = Vec::new();
    while let Some(luma) = enc.next_frame().unwrap() {
        for _ in 0..p.hold {
            video.push(luma.clone());
        }
    }
    #[allow(clippy::unnecessary_to_owned)]
    let make = |video: &[Vec<u8>]| video.to_vec().into_iter().map(Ok::<_, std::io::Error>);
    let head = probe_head(make(&video)).unwrap().header;
    assert_eq!((head.k, head.m, head.depth, head.hold), (3, 2, 3, 2));
    let tail = probe_tail(make(&video[video.len().saturating_sub(60)..]), &head);
    assert_eq!(tail.stream_len, Some(bytes.len() as u64));
    assert!(tail.copy.iter().all(Option::is_some));
    let info = StreamInfo {
        layout: p.layout,
        stream_id: head.stream_id,
        k: head.k,
        m: head.m,
        depth: head.depth,
        hold: head.hold,
        stream_len: tail.stream_len.unwrap(),
        copy: tail.copy,
    };
    // whole, and with three consecutive frames (six video frames) removed from the middle
    for cut in [None, Some(2usize)] {
        let mut v = video.clone();
        if let Some(at) = cut {
            v.drain(at * 2..(at + 3) * 2);
        }
        let mut r = Reader2::new(
            info.clone(),
            VideoSource::new(v.into_iter().map(Ok::<_, std::io::Error>), info.clone()),
        )
        .unwrap();
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, bytes, "cut {cut:?}");
    }
}

#[test]
fn a_stream_with_its_end_cut_gives_its_start_and_rebuilds_full_superblocks() {
    let p = params(3, 2, 3); // superblocks of 9 data frames and 6 parity frames: 15 frames each
    let payload = p.layout.payload_len();
    let bytes = data(30 * payload + 77, 9); // 31 data frames: 9, 9, 9 and 4
    let mut enc = Encoder2::new(&bytes[..], p).unwrap();
    let mut video: Vec<Vec<u8>> = Vec::new();
    while let Some(luma) = enc.next_frame().unwrap() {
        video.push(luma);
    }
    let info = StreamInfo {
        layout: p.layout,
        stream_id: p.stream_id,
        k: p.k,
        m: p.m,
        depth: p.depth,
        hold: 1,
        stream_len: 0,
        copy: Vec::new(),
    };
    let salvage = |v: Vec<Vec<u8>>| -> (Vec<u8>, SalvageStop) {
        let mut s = Salvage2::new(v.into_iter().map(Ok::<_, std::io::Error>), info.clone());
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        (out, s.stop())
    };
    // two whole superblocks
    let (out, stop) = salvage(video[..30].to_vec());
    assert_eq!((out.len(), stop.data_frames), (18 * payload, 18));
    assert_eq!(out, bytes[..18 * payload]);
    // five data frames of the third, no parity yet
    let (out, stop) = salvage(video[..35].to_vec());
    assert_eq!(out, bytes[..23 * payload]);
    assert_eq!(stop.data_frames, 23);
    // a data frame of the first lost: rebuilt from its group, because later frames show it was full
    let mut v = video[..35].to_vec();
    v.remove(4);
    let (out, stop) = salvage(v);
    assert_eq!(out, bytes[..23 * payload]);
    assert_eq!(stop.rebuilt, 1);
    // a data frame lost in the last superblock seen, which has no parity: the stream ends there
    let mut v = video[..35].to_vec();
    v.remove(33);
    let (out, _) = salvage(v);
    assert_eq!(out, bytes[..21 * payload]);
    // into the short last superblock
    let (out, _) = salvage(video[..47].to_vec());
    assert_eq!(out, bytes[..29 * payload]);
    // more frames of one group lost than it has parity: it ends at the first data frame gone
    let mut v = video[..35].to_vec();
    for at in [7, 4, 1] {
        v.remove(at); // all three of group 1 of the first superblock, m = 2
    }
    let (out, _) = salvage(v);
    assert_eq!(out, bytes[..payload]);
}

#[test]
fn the_loss_map_names_lost_frames_and_the_data_no_group_can_rebuild() {
    use pellicula_format::layout2::Plan;
    // k = 3, m = 2, D = 3: superblocks of 9 data and 6 parity frames; 20 data frames in all
    let plan = Plan::new(3, 2, 3, 20).unwrap();
    let all = |_: u64| true;
    let clean = pellicula_codec::loss_map(&plan, all, 0);
    assert_eq!(
        (clean.body_frames, clean.lost.len(), clean.unrecoverable.len()),
        (plan.total_frames(), 0, 0)
    );
    // two frames of one group lost: all rebuildable; seqs 0 and 3 are data frames 0 and 3 (group 0)
    let two = pellicula_codec::loss_map(&plan, |s| s != 0 && s != 3, 0);
    assert_eq!(
        (two.lost.clone(), two.unrecoverable.len(), two.worst_group_missing),
        (vec![0, 3], 0, 2)
    );
    // three in one group: its lost data frames cannot come back
    let three = pellicula_codec::loss_map(&plan, |s| ![0, 3, 6].contains(&s), 0);
    assert_eq!((three.unrecoverable.clone(), three.worst_group_missing), (vec![0, 3, 6], 3));
    // the header copy supplies the first data frames
    let rescued = pellicula_codec::loss_map(&plan, |s| ![0, 3, 6].contains(&s), 1);
    assert_eq!(rescued.unrecoverable, vec![3, 6]);
    // a lost parity frame costs no data while the group has enough left: data 0 and parity seq 9
    let parity = pellicula_codec::loss_map(&plan, |s| ![0, 9].contains(&s), 0);
    assert_eq!(parity.unrecoverable, Vec::<u64>::new());
    // a hole of D * m = 6 frames in a row loses nothing in full superblocks (the first 30 frames),
    // and e * m = 4 in the last, which has 2 groups
    for start in 0..plan.total_frames() - 3 {
        if start == 29 {
            continue; // 5 frames land in the last superblock, which rebuilds 4 in a row
        }
        let width = if start >= 30 { 4 } else { 6 };
        let hole = pellicula_codec::loss_map(&plan, |s| s < start || s >= start + width, 0);
        assert!(hole.unrecoverable.is_empty(), "hole at {start}: {:?}", hole.unrecoverable);
    }
}
