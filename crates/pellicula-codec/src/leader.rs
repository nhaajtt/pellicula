//! The leader of a format 2 volume that is for people (FORMAT-2.md, chapter 8): the plain-text
//! description of the format, drawn as frames of kind 1.

use pellicula_format::header2::{Header2, Kind};
use pellicula_format::{Layout, frame, group};

use crate::encode2::Encode2Error;
use crate::modem;

/// The plain-text description of the format that every video of this revision carries. A
/// reader never interprets it; its bytes are fixed by the revision.
pub const FORMAT_CARD: &[u8] = include_bytes!("../assets/format-card.txt");

/// The first release of the program that reads format 2: what the first card tells a person
/// who needs to get the files back. A constant of the format, not of the crate's version.
pub const READER_VERSION: &str = "0.7";

/// Seconds the three cards of the leader are shown, together: the description begins this long
/// after the start of a video that has its whole leader.
pub const CARDS_SECONDS: u32 = 25;

/// Most bytes the description may have.
pub const MAX_CARD: usize = 64 * 1024;

/// Video frames each frame of the description is shown for.
pub const CARD_HOLD: u8 = 3;

/// The profile of the description's frames: the largest cells, which survive the most.
const PROFILE: u8 = 16;

/// The frames that draw `text` as the description: kind 1, profile 16, stream id zero, one
/// group of `k` data frames and as many parity frames, every frame FINAL with the text length.
///
/// # Errors
///
/// The text is empty or longer than [`MAX_CARD`].
pub fn description_frames(text: &[u8]) -> Result<Vec<Vec<u8>>, Encode2Error> {
    let layout = Layout::from_profile(PROFILE).ok_or(Encode2Error::TooLong)?;
    if text.is_empty() || text.len() > MAX_CARD {
        return Err(Encode2Error::TooLong);
    }
    let payload = layout.payload_len();
    let mut data: Vec<Vec<u8>> = text.chunks(payload).map(<[u8]>::to_vec).collect();
    if let Some(last) = data.last_mut() {
        last.resize(payload, 0);
    }
    let k = u8::try_from(data.len()).map_err(|_| Encode2Error::TooLong)?;
    let parity = group::parity_frames(&data, usize::from(k)).map_err(|_| Encode2Error::TooLong)?;
    let length = u64::try_from(text.len()).map_err(|_| Encode2Error::TooLong)?;
    let mut drawn = Vec::new();
    for (i, body) in data.iter().chain(&parity).enumerate() {
        let header = Header2 {
            profile: PROFILE,
            stream_id: [0; 8],
            sequence: u32::try_from(i).map_err(|_| Encode2Error::TooLong)?,
            k,
            m: k,
            depth: 1,
            kind: Kind::Leader,
            hold: CARD_HOLD,
            volume: 0,
            stream_len: Some(length),
        };
        let encoded = header.encode().map_err(Encode2Error::Params)?;
        let cells = frame::encode_body(layout, body).map_err(|_| Encode2Error::TooLong)?;
        drawn.push(modem::render(layout, &encoded, &cells));
    }
    Ok(drawn)
}

/// Read the description back from the frames of a video: the text, or `None` when no
/// description can be read whole. Frames of any other kind are passed over. This is for
/// checking what was written (and a video that was re-encoded); a reader of the stream never
/// needs it.
pub fn read_description(frames: impl Iterator<Item = std::io::Result<Vec<u8>>>) -> Option<Vec<u8>> {
    use crate::modem::{Accumulator, read_header2};
    let layout = Layout::from_profile(PROFILE)?;
    let mut found: Vec<Option<Vec<u8>>> = Vec::new();
    let mut shape = None;
    let mut pending: Option<(Header2, f32, Accumulator)> = None;
    let mut done = Vec::new();
    for luma in frames {
        let luma = luma.ok()?;
        match read_header2(&luma) {
            Some((h, t)) if h.kind == Kind::Leader && h.profile == PROFILE => match &mut pending {
                Some((p, _, sum)) if *p == h => sum.add(&luma),
                _ => done.extend(pending.replace((h, t, Accumulator::new(&luma)))),
            },
            _ => done.extend(pending.take()),
        }
    }
    done.extend(pending);
    for (h, t, sum) in done {
        let Some(length) = h.stream_len else { continue };
        shape = Some((usize::from(h.k), usize::from(h.m), length));
        let total = usize::from(h.k) + usize::from(h.m);
        found.resize(total, None);
        if let (Some(slot), Ok(body)) =
            (found.get_mut(usize::try_from(h.sequence).ok()?), sum.body(layout, t))
        {
            slot.get_or_insert(body);
        }
    }
    let (k, _, length) = shape?;
    group::rebuild(&mut found, k, layout.payload_len()).ok()?;
    let text: Vec<u8> = found.into_iter().take(k).flatten().flatten().collect();
    (text.len() >= usize::try_from(length).ok()?).then(|| {
        let mut text = text;
        text.truncate(usize::try_from(length).unwrap_or(0));
        text
    })
}
