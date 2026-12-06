//! Where things sit in a frame.
//!
//! Every frame is 1920 by 1080 luma samples. The header is drawn twice, in a
//! band at the top and again at the bottom, always with 8-pixel cells so that
//! it can be read before anything else is known. The body fills the rows in
//! between with square cells whose size is chosen by the profile.
//!
//! The body bytes are a whole number of 255-byte Reed-Solomon codewords,
//! interleaved so that a damaged patch of the picture is spread across all
//! of them.

/// Frame width in pixels.
pub const WIDTH: usize = 1920;
/// Frame height in pixels.
pub const HEIGHT: usize = 1080;
/// Edge of a header cell in pixels.
pub const HEADER_CELL: usize = 8;
/// Header cells per row.
pub const HEADER_COLS: usize = WIDTH / HEADER_CELL;
/// Rows of header cells in each band.
pub const HEADER_ROWS: usize = 3;
/// Height of one header band in pixels.
pub const HEADER_BAND: usize = HEADER_CELL * HEADER_ROWS;
/// Parity bytes in each 255-byte body codeword.
pub const BODY_PARITY: usize = 32;
/// Length of a body codeword.
pub const CODEWORD: usize = pellicula_fec::MAX_CODEWORD;
/// Data bytes in each body codeword.
pub const CODEWORD_DATA: usize = CODEWORD - BODY_PARITY;
/// Bytes of checksum at the end of the frame payload.
pub const PAYLOAD_CRC: usize = 4;

// The encoded header must fit in one band.
const _: () = assert!(crate::header::ENCODED_LEN * 8 <= HEADER_COLS * HEADER_ROWS);

/// Geometry of the body for one profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Layout {
    cell: usize,
}

impl Layout {
    /// Cell sizes the format allows, in pixels.
    pub const CELLS: [u8; 3] = [4, 8, 16];

    /// Layout for a profile byte, which is the body cell edge in pixels.
    #[must_use]
    pub fn from_profile(profile: u8) -> Option<Self> {
        Self::CELLS.contains(&profile).then_some(Self { cell: usize::from(profile) })
    }

    /// The profile byte stored in frame headers.
    #[must_use]
    pub fn profile(self) -> u8 {
        // `cell` only ever comes from `CELLS`.
        u8::try_from(self.cell).unwrap_or(u8::MAX)
    }

    /// Edge of a body cell in pixels.
    #[must_use]
    pub fn cell(self) -> usize {
        self.cell
    }

    /// Body cells per row.
    #[must_use]
    pub fn cols(self) -> usize {
        WIDTH / self.cell
    }

    /// Rows of body cells.
    #[must_use]
    pub fn rows(self) -> usize {
        (HEIGHT - 2 * HEADER_BAND) / self.cell
    }

    /// Codewords in the body.
    #[must_use]
    pub fn codewords(self) -> usize {
        self.cols() * self.rows() / 8 / CODEWORD
    }

    /// Bytes drawn in the body: codewords with their parity.
    #[must_use]
    pub fn body_len(self) -> usize {
        self.codewords() * CODEWORD
    }

    /// Bytes of the stream carried by one frame.
    #[must_use]
    pub fn payload_len(self) -> usize {
        self.codewords() * CODEWORD_DATA - PAYLOAD_CRC
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_tile_the_picture_between_the_header_bands() {
        assert_eq!(HEADER_COLS, 240);
        assert_eq!(HEADER_BAND, 24);
        for profile in Layout::CELLS {
            let layout = Layout::from_profile(profile).unwrap();
            assert_eq!(layout.cell(), usize::from(profile));
            assert_eq!(layout.cols() * layout.cell(), WIDTH);
            let body = HEIGHT - 2 * HEADER_BAND;
            assert!(layout.rows() * layout.cell() <= body);
            assert!((layout.rows() + 1) * layout.cell() > body);
            assert!(layout.body_len() * 8 <= layout.cols() * layout.rows());
            assert_eq!(layout.body_len(), layout.codewords() * 255);
        }
    }

    #[test]
    fn known_profiles() {
        let sizes: Vec<_> = Layout::CELLS
            .iter()
            .map(|&p| {
                let l = Layout::from_profile(p).unwrap();
                assert_eq!(l.profile(), p);
                assert!(l.body_len() * 8 <= l.cols() * l.rows());
                assert!(l.rows() * l.cell() + 2 * HEADER_BAND <= HEIGHT);
                (l.cols(), l.rows(), l.codewords(), l.payload_len())
            })
            .collect();
        assert_eq!(sizes, [(480, 258, 60, 13376), (240, 129, 15, 3341), (120, 64, 3, 665)]);
    }

    #[test]
    fn unknown_profiles_are_refused() {
        for p in [0, 1, 2, 3, 5, 7, 9, 32, 255] {
            assert_eq!(Layout::from_profile(p), None);
        }
    }
}
