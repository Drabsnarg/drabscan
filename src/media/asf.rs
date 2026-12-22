//! WMV and WMA: ASF objects, each named by a 16-byte id.

use super::{Tracks, fourcc, riff, source::Source};
use std::io;

pub const HEADER: [u8; 16] = [
    0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C,
];
const STREAM: [u8; 16] = [
    0x91, 0x07, 0xDC, 0xB7, 0xB7, 0xA9, 0xCF, 0x11, 0x8E, 0xE6, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65,
];
const VIDEO: [u8; 16] = [
    0xC0, 0xEF, 0x19, 0xBC, 0x4D, 0x5B, 0xCF, 0x11, 0xA8, 0xFD, 0x00, 0x80, 0x5F, 0x5C, 0x44, 0x2B,
];
const AUDIO: [u8; 16] = [
    0x40, 0x9E, 0x69, 0xF8, 0x4D, 0x5B, 0xCF, 0x11, 0xA8, 0xFD, 0x00, 0x80, 0x5F, 0x5C, 0x44, 0x2B,
];
/// Fixed fields of a stream object before its format data.
const FORMAT: u64 = 54;

pub fn probe(src: &mut Source) -> io::Result<Option<String>> {
    let mut tracks = Tracks::default();
    let mut at = 30;
    for _ in 0..1000 {
        let Some(id) = src.array::<16>(at)? else { break };
        let Some(size) = src.array::<8>(at + 16)? else { break };
        let size = u64::from_le_bytes(size);
        let body = at + 24;
        if id == STREAM {
            match src.array::<16>(body)? {
                Some(VIDEO) => {
                    // Width, height and two small fields, then a bitmap header.
                    if let Some(code) = src.array::<4>(body + FORMAT + 11 + 16)? {
                        tracks.video = Some(fourcc::video(code, &[]));
                        break;
                    }
                }
                Some(AUDIO) if tracks.audio.is_none() => {
                    if let Some(tag) = src.array::<2>(body + FORMAT)? {
                        tracks.audio = Some(riff::wave_format(u16::from_le_bytes(tag)));
                    }
                }
                _ => {}
            }
        }
        if size < 24 {
            break;
        }
        at = at.saturating_add(size);
    }
    Ok(tracks.label())
}
