//! Recognising a picture by its bytes and reading how much memory it takes, without decoding it.

use std::fmt;

/// The longest side a picture may have. Every format's decoder in the view goes further, but no
/// honest mail does.
pub const MAX_SIDE: u32 = 32_767;

/// The most pixels a picture may have: 64 million are 256 MB once decoded. A file of a few
/// kilobytes can claim gigabytes.
pub const MAX_PIXELS: u64 = 64_000_000;

/// The most pixels all pictures of one message may have together. The view's process took 1.2 GB for
/// four pictures of 62 million pixels, whatever came on top: this is half of that, and ten
/// photographs of 12 million.
pub const MAX_MESSAGE_PIXELS: u64 = 128_000_000;

/// How many times its pixels an animated picture counts: the view holds the frame shown and those the
/// next one is made of, however many there are.
const ANIMATED: u64 = 3;

/// The raster formats that are shown. SVG is not among them: it is a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Portable Network Graphics, animated or not.
    Png,
    /// JPEG.
    Jpeg,
    /// GIF, animated or not.
    Gif,
    /// WebP, animated or not.
    Webp,
    /// Windows bitmap: what older Outlook versions make of a pasted picture.
    Bmp,
}

impl Format {
    /// The media type, for whoever shows the picture.
    #[must_use]
    pub const fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
            Self::Bmp => "image/bmp",
        }
    }
}

/// Why bytes are not shown as a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PictureProblem {
    /// None of the formats in [`Format`].
    #[error("not a picture in a format that is shown")]
    Unknown,
    /// It starts as one, but its size cannot be read.
    #[error("the picture is damaged")]
    Damaged,
    /// It has more pixels than [`MAX_PIXELS`] (an animated one a third of them) or a side longer than
    /// [`MAX_SIDE`].
    #[error("the picture is too large to be shown")]
    TooLarge,
    /// The pictures of the message before it left it no room ([`MAX_MESSAGE_PIXELS`]).
    #[error("the message has too many large pictures")]
    NoRoom,
}

/// What a picture says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Measure {
    pub(crate) format: Format,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// What it counts for: its pixels, or a multiple of them when it moves.
    pub(crate) pixels: u64,
}

/// Reads the format and the size of `bytes`, and whether they may be shown.
pub(crate) fn measure(bytes: &[u8]) -> Result<Measure, PictureProblem> {
    let format = format_of(bytes).ok_or(PictureProblem::Unknown)?;
    let size = match format {
        Format::Png => png(bytes),
        Format::Jpeg => jpeg(bytes),
        Format::Gif => gif(bytes),
        Format::Webp => webp(bytes),
        Format::Bmp => bmp(bytes),
    };
    let (width, height) = size
        .filter(|&(width, height)| width > 0 && height > 0)
        .ok_or(PictureProblem::Damaged)?;
    let moves = match format {
        Format::Png => is_animated_png(bytes),
        Format::Gif => is_animated_gif(bytes),
        Format::Webp => is_animated_webp(bytes),
        Format::Jpeg | Format::Bmp => false,
    };
    let pixels = u64::from(width) * u64::from(height) * if moves { ANIMATED } else { 1 };
    if width > MAX_SIDE || height > MAX_SIDE || pixels > MAX_PIXELS {
        return Err(PictureProblem::TooLarge);
    }
    Ok(Measure {
        format,
        width,
        height,
        pixels,
    })
}

/// What is left of [`MAX_MESSAGE_PIXELS`] for the pictures of one message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PictureRoom(u64);

impl Default for PictureRoom {
    fn default() -> Self {
        Self(MAX_MESSAGE_PIXELS)
    }
}

impl PictureRoom {
    /// The room beside the pictures inside the message's HTML, which the sanitiser has counted
    /// ([`Report::data_pixels`](crate::Report::data_pixels)).
    #[must_use]
    pub const fn beside(data_pixels: u64) -> Self {
        Self(MAX_MESSAGE_PIXELS.saturating_sub(data_pixels))
    }

    /// Takes the room `picture` needs.
    ///
    /// # Errors
    ///
    /// [`PictureProblem::NoRoom`] when there is not enough; a smaller one may still find its place.
    pub fn take(&mut self, picture: &Picture) -> Result<(), PictureProblem> {
        self.take_pixels(picture.pixels)
            .then_some(())
            .ok_or(PictureProblem::NoRoom)
    }

    pub(crate) fn take_pixels(&mut self, pixels: u64) -> bool {
        self.0
            .checked_sub(pixels)
            .map(|left| self.0 = left)
            .is_some()
    }
}

/// The bytes of a picture that may be shown.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    format: Format,
    width: u32,
    height: u32,
    pixels: u64,
    bytes: Vec<u8>,
}

impl Picture {
    /// Reads the format and the size of `bytes` and keeps them if they may be shown. What the
    /// sender calls the format (a media type, a file name) is not asked for: it may lie.
    ///
    /// # Errors
    ///
    /// [`PictureProblem`] says why they may not.
    pub fn read(bytes: Vec<u8>) -> Result<Self, PictureProblem> {
        let Measure {
            format,
            width,
            height,
            pixels,
        } = measure(&bytes)?;
        Ok(Self {
            format,
            width,
            height,
            pixels,
            bytes,
        })
    }

    /// Its format.
    #[must_use]
    pub const fn format(&self) -> Format {
        self.format
    }

    /// Its width and height in pixels.
    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// How many pixels it counts for: more than it has when it moves.
    #[must_use]
    pub const fn pixels(&self) -> u64 {
        self.pixels
    }

    /// The bytes as they came.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl fmt::Debug for Picture {
    /// Not the bytes: they are the message's content.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Picture")
            .field("format", &self.format)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("pixels", &self.pixels)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

fn format_of(bytes: &[u8]) -> Option<Format> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Format::Png)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(Format::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(Format::Gif)
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some(Format::Webp)
    } else if bytes.starts_with(b"BM") && matches!(le32(bytes, 14), Some(12 | 40..=124)) {
        // "BM" alone starts many a text; the size of the header that follows does not.
        Some(Format::Bmp)
    } else {
        None
    }
}

fn array<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn be16(bytes: &[u8], at: usize) -> Option<u32> {
    array(bytes, at).map(|b| u32::from(u16::from_be_bytes(b)))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    array(bytes, at).map(u32::from_be_bytes)
}

fn le16(bytes: &[u8], at: usize) -> Option<u32> {
    array(bytes, at).map(|b| u32::from(u16::from_le_bytes(b)))
}

fn le24(bytes: &[u8], at: usize) -> Option<u32> {
    array(bytes, at).map(|[a, b, c]| u32::from_le_bytes([a, b, c, 0]))
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    array(bytes, at).map(u32::from_le_bytes)
}

/// The header chunk comes first, always.
fn png(bytes: &[u8]) -> Option<(u32, u32)> {
    (bytes.get(12..16)? == b"IHDR").then_some(())?;
    Some((be32(bytes, 16)?, be32(bytes, 20)?))
}

/// Whether an `acTL` chunk comes before the picture's data: a decoder ignores a later one.
fn is_animated_png(bytes: &[u8]) -> bool {
    let mut at = 8_usize;
    while let (Some(length), Some(kind)) = (be32(bytes, at), array::<4>(bytes, at + 4)) {
        match &kind {
            b"acTL" => return true,
            b"IDAT" => return false,
            // The length, the kind and a checksum are not counted.
            _ => at = at.saturating_add(length as usize + 12),
        }
    }
    false
}

/// The length of a GIF's colour table, by the flags in front of it.
fn colours(flags: u8) -> usize {
    if flags & 0x80 == 0 {
        0
    } else {
        3 << ((flags & 7) + 1)
    }
}

/// Behind the data blocks at `at` and the empty one that ends them.
fn after_blocks(bytes: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let length = usize::from(*bytes.get(at)?);
        at += 1 + length;
        if length == 0 {
            return Some(at);
        }
    }
}

/// Where the next frame of a GIF starts, from `at` on: extensions can come before it.
fn gif_frame(bytes: &[u8], mut at: usize) -> Option<usize> {
    while bytes.get(at) == Some(&0x21) {
        at = after_blocks(bytes, at + 2)?;
    }
    (*bytes.get(at)? == 0x2c).then_some(at)
}

fn gif_first_frame(bytes: &[u8]) -> Option<usize> {
    gif_frame(bytes, 13 + colours(*bytes.get(10)?))
}

/// The canvas, or the first frame where that reaches beyond it: decoders then enlarge the canvas.
fn gif(bytes: &[u8]) -> Option<(u32, u32)> {
    let (width, height) = (le16(bytes, 6)?, le16(bytes, 8)?);
    let at = gif_first_frame(bytes)?;
    let right = le16(bytes, at + 1)? + le16(bytes, at + 5)?;
    let bottom = le16(bytes, at + 3)? + le16(bytes, at + 7)?;
    Some((width.max(right), height.max(bottom)))
}

/// Whether there is a second frame.
fn is_animated_gif(bytes: &[u8]) -> bool {
    gif_first_frame(bytes)
        .and_then(|at| {
            // The frame's own colours, the size of its codes, and its data.
            let data = at + 11 + colours(*bytes.get(at + 9)?);
            gif_frame(bytes, after_blocks(bytes, data)?)
        })
        .is_some()
}

/// Whether the extended header says so: a decoder ignores frames without it.
fn is_animated_webp(bytes: &[u8]) -> bool {
    bytes.get(12..16) == Some(b"VP8X") && bytes.get(20).is_some_and(|flags| flags & 2 != 0)
}

fn webp(bytes: &[u8]) -> Option<(u32, u32)> {
    match bytes.get(12..16)? {
        // Lossy: a frame header with its start code, then 14 bits a side.
        b"VP8 " => {
            (bytes.get(23..26)? == [0x9d, 0x01, 0x2a]).then_some(())?;
            Some((le16(bytes, 26)? & 0x3fff, le16(bytes, 28)? & 0x3fff))
        }
        // Lossless: a signature, then 14 bits a side, less one.
        b"VP8L" => {
            (*bytes.get(20)? == 0x2f).then_some(())?;
            let bits = le32(bytes, 21)?;
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        // Extended: the canvas, 24 bits a side, less one.
        b"VP8X" => Some((le24(bytes, 24)? + 1, le24(bytes, 27)? + 1)),
        _ => None,
    }
}

fn bmp(bytes: &[u8]) -> Option<(u32, u32)> {
    if le32(bytes, 14)? == 12 {
        return Some((le16(bytes, 18)?, le16(bytes, 20)?));
    }
    // Signed; a negative height is a picture stored from the top.
    let side = |at| array(bytes, at).map(|b| i32::from_le_bytes(b).unsigned_abs());
    Some((side(18)?, side(22)?))
}

/// The size is in the frame header, behind segments of any number (a profile, a thumbnail).
fn jpeg(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        (*bytes.get(at)? == 0xff).then_some(())?;
        let marker = *bytes.get(at + 1)?;
        match marker {
            // A fill byte.
            0xff => at += 1,
            // Markers without a segment.
            0x01 | 0xd0..=0xd7 => at += 2,
            // Every frame header but DHT (c4), JPG (c8) and DAC (cc).
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                return Some((be16(bytes, at + 7)?, be16(bytes, at + 5)?));
            }
            // The scan or the end came before any frame.
            0xd8..=0xda | 0x00 => return None,
            _ => {
                let length = be16(bytes, at + 2)?;
                (length >= 2).then_some(())?;
                at += 2 + length as usize;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn png_of(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes
    }

    fn jpeg_of(width: u16, height: u16, before: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xd8];
        bytes.extend(before);
        bytes.extend([0xff, 0xc2, 0, 17, 8]);
        bytes.extend(height.to_be_bytes());
        bytes.extend(width.to_be_bytes());
        bytes
    }

    fn gif_of(canvas: (u16, u16), frame: (u16, u16), offset: (u16, u16)) -> Vec<u8> {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend(canvas.0.to_le_bytes());
        bytes.extend(canvas.1.to_le_bytes());
        // A palette of four colours.
        bytes.extend([0x81, 0, 0]);
        bytes.extend([0; 12]);
        // A comment in two blocks.
        bytes.extend([0x21, 0xfe, 2, b'h', b'i', 1, b'!', 0]);
        bytes.push(0x2c);
        for side in [offset.0, offset.1, frame.0, frame.1] {
            bytes.extend(side.to_le_bytes());
        }
        bytes.push(0);
        bytes
    }

    fn webp_of(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0WEBP".to_vec();
        bytes.extend(kind);
        bytes.extend([0; 4]);
        bytes.extend(body);
        bytes
    }

    fn bmp_of(width: i32, height: i32) -> Vec<u8> {
        let mut bytes = b"BM".to_vec();
        bytes.extend([0; 12]);
        bytes.extend(40_u32.to_le_bytes());
        bytes.extend(width.to_le_bytes());
        bytes.extend(height.to_le_bytes());
        bytes
    }

    fn size_of(bytes: Vec<u8>) -> Result<(Format, u32, u32), PictureProblem> {
        Picture::read(bytes).map(|picture| {
            let (width, height) = picture.size();
            (picture.format(), width, height)
        })
    }

    #[test]
    fn every_format_is_read_by_its_bytes() {
        let lossless = 0x2f_u8;
        let bits: u32 = 299 + 199 * (1 << 14);
        let mut vp8l = vec![lossless];
        vp8l.extend(bits.to_le_bytes());
        let mut os2 = b"BM".to_vec();
        os2.extend([0; 12]);
        os2.extend(12_u32.to_le_bytes());
        os2.extend([5, 0, 6, 0]);
        for (bytes, format, width, height) in [
            (png_of(300, 200), Format::Png, 300, 200),
            (jpeg_of(300, 200, &[]), Format::Jpeg, 300, 200),
            (
                jpeg_of(300, 200, &[0xff, 0xe0, 0, 4, 0xff, 0xc0, 0xff, 0x01]),
                Format::Jpeg,
                300,
                200,
            ),
            (
                gif_of((300, 200), (300, 200), (0, 0)),
                Format::Gif,
                300,
                200,
            ),
            (gif_of((1, 1), (300, 200), (10, 5)), Format::Gif, 310, 205),
            (
                webp_of(*b"VP8 ", &[0, 0, 0, 0x9d, 1, 0x2a, 44, 0x41, 200, 0]),
                Format::Webp,
                300,
                200,
            ),
            (webp_of(*b"VP8L", &vp8l), Format::Webp, 300, 200),
            (
                webp_of(*b"VP8X", &[0, 0, 0, 0, 43, 1, 0, 199, 0, 0]),
                Format::Webp,
                300,
                200,
            ),
            (bmp_of(300, -200), Format::Bmp, 300, 200),
            (os2, Format::Bmp, 5, 6),
        ] {
            assert_eq!(size_of(bytes), Ok((format, width, height)));
        }
    }

    #[test]
    fn what_is_no_raster_picture_is_refused() {
        for bytes in [
            &b""[..],
            b"<svg xmlns='http://www.w3.org/2000/svg'/>",
            b"<html>",
            b"%PDF-1.7",
            b"BM is how this letter starts, and it goes on",
            b"RIFF\0\0\0\0WAVEfmt ",
            b"\x89PNG\r\n",
            b"\0\0\x01\0",
        ] {
            assert_eq!(size_of(bytes.to_vec()), Err(PictureProblem::Unknown));
        }
    }

    #[test]
    fn a_picture_without_a_size_is_damaged() {
        let no_frame = [0xff, 0xd8, 0xff, 0xda, 0, 2].to_vec();
        let bad_length = [0xff, 0xd8, 0xff, 0xe0, 0, 1, 0xff, 0xc0].to_vec();
        for bytes in [
            png_of(0, 5),
            png_of(5, 0),
            png_of(5, 5)[..20].to_vec(),
            b"\x89PNG\r\n\x1a\n\0\0\0\x0dtEXt\0\0\0\x05\0\0\0\x05".to_vec(),
            b"GIF89a\x05\0\x05\0\0\0\0\x3b".to_vec(),
            b"GIF89a\x05\0\x05\0\0\0\0\x21\xfe\xff".to_vec(),
            webp_of(*b"ALPH", &[0; 20]),
            webp_of(*b"VP8 ", &[0; 20]),
            webp_of(*b"VP8L", &[0; 20]),
            no_frame,
            bad_length,
            [0xff, 0xd8, 0xff].to_vec(),
        ] {
            assert_eq!(size_of(bytes), Err(PictureProblem::Damaged));
        }
    }

    #[test]
    fn a_small_file_that_decodes_to_gigabytes_is_refused() {
        for bytes in [
            png_of(100_000, 100_000),
            png_of(8_001, 8_000),
            png_of(MAX_SIDE + 1, 1),
            png_of(u32::MAX, u32::MAX),
            gif_of((1, 1), (65_535, 65_535), (0, 0)),
            jpeg_of(65_535, 65_535, &[]),
            webp_of(*b"VP8X", &[0, 0, 0, 0, 255, 255, 255, 255, 255, 255]),
            bmp_of(i32::MIN, 1),
        ] {
            assert_eq!(size_of(bytes), Err(PictureProblem::TooLarge));
        }
        assert!(size_of(png_of(8_000, 8_000)).is_ok());
        assert!(size_of(png_of(1, MAX_SIDE)).is_ok());
    }

    #[test]
    fn debug_shows_no_bytes() {
        let picture = Picture::read(png_of(3, 2)).unwrap();
        assert_eq!(picture.bytes().len(), 24);
        assert_eq!(
            format!("{picture:?}"),
            "Picture { format: Png, width: 3, height: 2, pixels: 6, bytes: 24 }"
        );
    }

    proptest! {
        #[test]
        fn any_bytes_are_read_without_a_panic(
            start in prop::sample::select(vec![
                &b""[..], b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR", b"\xff\xd8\xff", b"GIF89a",
                b"RIFF\0\0\0\0WEBPVP8 ", b"RIFF\0\0\0\0WEBPVP8L", b"RIFF\0\0\0\0WEBPVP8X",
                b"BM\0\0\0\0\0\0\0\0\0\0\0\0\x28\0\0\0",
            ]),
            rest in prop::collection::vec(any::<u8>(), 0..200),
        ) {
            let mut bytes = start.to_vec();
            bytes.extend(rest);
            if let Ok(picture) = Picture::read(bytes) {
                let (width, height) = picture.size();
                prop_assert!(width > 0 && height > 0 && width <= MAX_SIDE && height <= MAX_SIDE);
                prop_assert!(u64::from(width) * u64::from(height) <= MAX_PIXELS);
            }
        }
    }

    /// A GIF with `frames` frames of the canvas's size.
    fn moving_gif(side: u16, frames: usize) -> Vec<u8> {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend([side.to_le_bytes(), side.to_le_bytes()].concat());
        bytes.extend([0, 0, 0]);
        for _ in 0..frames {
            // A pause, then the frame with two colours of its own.
            bytes.extend([0x21, 0xf9, 4, 0, 5, 0, 0, 0]);
            bytes.extend([0x2c, 0, 0, 0, 0]);
            bytes.extend([side.to_le_bytes(), side.to_le_bytes()].concat());
            bytes.push(0x80);
            bytes.extend([0; 6]);
            bytes.extend([2, 2, 0x44, 1, 0]);
        }
        bytes.push(0x3b);
        bytes
    }

    fn png_with(side: u32, chunks: &[&[u8; 4]]) -> Vec<u8> {
        let mut bytes = png_of(side, side);
        bytes.extend([8, 0, 0, 0, 0, 0, 0, 0, 0]);
        for kind in chunks {
            bytes.extend([0, 0, 0, 1]);
            bytes.extend(*kind);
            bytes.extend([0; 5]);
        }
        bytes
    }

    #[test]
    fn a_picture_that_moves_counts_three_times() {
        let webp = |flags| {
            let header = [flags, 0, 0, 0, 99, 0, 0, 99, 0, 0];
            [b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0".as_slice(), &header].concat()
        };
        for (bytes, pixels) in [
            (moving_gif(100, 1), 10_000),
            (moving_gif(100, 2), 30_000),
            (moving_gif(100, 50), 30_000),
            (png_with(100, &[b"IDAT"]), 10_000),
            (png_with(100, &[b"gAMA", b"acTL", b"IDAT"]), 30_000),
            (png_with(100, &[b"IDAT", b"acTL"]), 10_000),
            (png_with(100, &[b"gAMA"]), 10_000),
            (webp(0), 10_000),
            (webp(0x12), 30_000),
        ] {
            assert_eq!(measure(&bytes).unwrap().pixels, pixels);
        }
        // 25 million pixels.
        assert!(measure(&moving_gif(5000, 1)).is_ok());
        assert_eq!(measure(&moving_gif(5000, 2)), Err(PictureProblem::TooLarge));
    }

    #[test]
    fn the_pictures_of_a_message_share_its_room() {
        let large = Picture::read(png_of(8000, 8000)).unwrap();
        let small = Picture::read(png_of(10, 10)).unwrap();
        let mut room = PictureRoom::default();
        assert_eq!(room.take(&large), Ok(()));
        assert_eq!(room.take(&large), Ok(()));
        assert_eq!(room.take(&small), Err(PictureProblem::NoRoom));
        let mut room = PictureRoom::beside(100);
        assert_eq!(room.take(&large), Ok(()));
        assert_eq!(room.take(&large), Err(PictureProblem::NoRoom));
        assert_eq!(room.take(&small), Ok(()));
        assert_eq!(
            PictureRoom::beside(u64::MAX).take(&small),
            Err(PictureProblem::NoRoom)
        );
    }
}
