//! MXF (SMPTE ST 377-1): a flat run of items, each with a 16-byte key.
//!
//! The header describes every track. Its picture track names the codec with a
//! registered 16-byte label, which is all we need.

use super::{source::Source, unlisted};
use std::io;

const KEY: [u8; 4] = [0x06, 0x0E, 0x2B, 0x34];
/// Files may start with up to 64 KB of something else.
const MAX_RUN_IN: usize = 64 * 1024;
const MAX_ITEMS: usize = 20_000;

const PICTURE_CODING: u16 = 0x3201;
const ESSENCE_CONTAINER: u16 = 0x3004;

pub fn probe(src: &mut Source) -> io::Result<Option<String>> {
    let header =
        [0x06, 0x0E, 0x2B, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0D, 0x01, 0x02, 0x01, 0x01, 0x02];
    let Some(start) = super::find(src.read_up_to(0, MAX_RUN_IN)?, &header) else {
        return Ok(None);
    };
    let mut at = start as u64;
    let mut sound = false;
    for item in 0..MAX_ITEMS {
        let Some((key, body, size)) = item_at(src, at)? else { break };
        let end = body.saturating_add(size);
        // Picture and sound data, or the next partition: the header is over.
        let essence = key[4..8] == [0x01, 0x02, 0x01, 0x01] && key[8] == 0x0D;
        let partition = key[..13] == header[..13] && matches!(key[13], 0x02..=0x04);
        if essence || (partition && item > 0) {
            break;
        }
        if key[4] == 0x02 && key[5] == 0x53 && key[8..14] == [0x0D, 0x01, 0x01, 0x01, 0x01, 0x01] {
            match key[14] {
                // Picture descriptors: generic, CDCI, RGBA and MPEG.
                0x27 | 0x28 | 0x29 | 0x51 => {
                    let coding = property(src, body, end, PICTURE_CODING)?;
                    let container = property(src, body, end, ESSENCE_CONTAINER)?;
                    let known = coding.as_ref().and_then(coding_name);
                    if let Some(name) = known.or(container.as_ref().and_then(container_name)) {
                        return Ok(Some(name.into()));
                    }
                    return Ok(Some(match coding.or(container) {
                        Some(label) => {
                            let hex: String =
                                label[8..].iter().map(|b| format!("{b:02x}")).collect();
                            unlisted(format!("MXF {hex}").as_bytes())
                        }
                        None => unlisted(&[]),
                    }));
                }
                // Sound descriptors: generic, AES3 and wave.
                0x42 | 0x47 | 0x48 => sound = true,
                _ => {}
            }
        }
        at = end;
    }
    Ok(sound.then(|| "Audio: PCM".into()))
}

/// Key, start of the value, and its length.
fn item_at(src: &mut Source, at: u64) -> io::Result<Option<([u8; 16], u64, u64)>> {
    let Some(key) = src.array::<16>(at)? else { return Ok(None) };
    if key[..4] != KEY {
        return Ok(None);
    }
    let Some([first]) = src.array::<1>(at + 16)? else { return Ok(None) };
    if first < 0x80 {
        return Ok(Some((key, at + 17, first as u64)));
    }
    let count = (first & 0x7F) as usize;
    let long = src.read_up_to(at + 17, count)?;
    if count == 0 || count > 8 || long.len() < count {
        return Ok(None);
    }
    let size = long.iter().fold(0u64, |n, &b| n << 8 | b as u64);
    Ok(Some((key, at + 17 + count as u64, size)))
}

/// A 16-byte property of a descriptor. Each is a 2-byte tag, a 2-byte size and a value.
fn property(src: &mut Source, mut at: u64, end: u64, tag: u16) -> io::Result<Option<[u8; 16]>> {
    for _ in 0..1000 {
        if at.saturating_add(4) > end {
            break;
        }
        let Some([a, b, c, d]) = src.array::<4>(at)? else { break };
        if u16::from_be_bytes([a, b]) == tag {
            return src.array::<16>(at + 4);
        }
        at += 4 + u16::from_be_bytes([c, d]) as u64;
    }
    Ok(None)
}

/// SMPTE picture coding labels: 06.0E.2B.34.04.01.01.xx.04.01.02.(01|02)...
fn coding_name(label: &[u8; 16]) -> Option<&'static str> {
    if label[..4] != KEY || label[8..11] != [0x04, 0x01, 0x02] {
        return None;
    }
    Some(match label[11..16] {
        [0x01, ..] => "Uncompressed video",
        [0x02, 0x01, 0x02, 0x01, _] => "MPEG-2 (IMX)",
        [0x02, 0x01, 0x01..=0x0F, ..] => "MPEG-2",
        [0x02, 0x01, 0x20, ..] => "MPEG-4 Visual",
        [0x02, 0x01, 0x32, 0x21..=0x3F, _] => "H.264 (AVC-Intra)",
        [0x02, 0x01, 0x30..=0x3F, ..] => "H.264",
        [0x02, 0x01, 0x40..=0x4F, ..] => "HEVC (H.265)",
        [0x02, 0x02, ..] => "DV",
        [0x02, 0x03, 0x01, ..] => "JPEG 2000",
        [0x02, 0x03, 0x06, 0x01, _] => "ProRes 422 Proxy",
        [0x02, 0x03, 0x06, 0x02, _] => "ProRes 422 LT",
        [0x02, 0x03, 0x06, 0x03, _] => "ProRes 422",
        [0x02, 0x03, 0x06, 0x04, _] => "ProRes 422 HQ",
        [0x02, 0x03, 0x06, 0x05, _] => "ProRes 4444",
        [0x02, 0x03, 0x06, 0x06, _] => "ProRes 4444 XQ",
        [0x02, 0x71, 0x24, ..] => "DNxHR 444",
        [0x02, 0x71, 0x25, ..] => "DNxHR HQX",
        [0x02, 0x71, 0x26, ..] => "DNxHR HQ",
        [0x02, 0x71, 0x27, ..] => "DNxHR SQ",
        [0x02, 0x71, 0x28, ..] => "DNxHR LB",
        [0x02, 0x71, ..] => "DNxHD",
        _ => return None,
    })
}

/// SMPTE container labels, for files that leave the picture coding out.
fn container_name(label: &[u8; 16]) -> Option<&'static str> {
    if label[..4] != KEY || label[8..13] != [0x0D, 0x01, 0x03, 0x01, 0x02] {
        return None;
    }
    Some(match label[13] {
        0x01 => "MPEG-2 (IMX)",
        0x02 => "DV",
        0x04 => "MPEG-2",
        0x05 => "Uncompressed video",
        0x0C => "JPEG 2000",
        0x10 => "H.264",
        0x11 => "DNxHD",
        0x1C => "ProRes",
        _ => return None,
    })
}
