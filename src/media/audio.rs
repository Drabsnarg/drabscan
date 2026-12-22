//! Sound-only formats that are recognised by their first bytes.

use super::{find, fourcc, source::Source};
use std::io;

pub fn probe(src: &mut Source, head: &[u8]) -> io::Result<Option<String>> {
    let name = match head {
        [b'f', b'L', b'a', b'C', ..] => "Audio: FLAC",
        [0x0B, 0x77, ..] => "Audio: Dolby Digital",
        [b'O', b'g', b'g', b'S', ..] => return ogg(src),
        [b'c', b'a', b'f', b'f', ..] => {
            // The description chunk is always first: sample rate, then format.
            return Ok(src.array::<4>(28)?.map(|code| match &code {
                b"aac " => "Audio: AAC".into(),
                code => fourcc::audio(*code, &[]),
            }));
        }
        [b'F', b'O', b'R', b'M', _, _, _, _, b'A', b'I', b'F', b'F', ..] => "Audio: PCM",
        [b'F', b'O', b'R', b'M', _, _, _, _, b'A', b'I', b'F', b'C', ..] => {
            let start = src.read_up_to(0, 4096)?;
            let code = find(start, b"COMM").and_then(|at| start.get(at + 26..at + 30));
            return Ok(code.map(|c| fourcc::audio([c[0], c[1], c[2], c[3]], &[])));
        }
        [b'I', b'D', b'3', _, _, _, a, b, c, d, ..] => {
            // Tag sizes use seven bits per byte.
            let size = [a, b, c, d].iter().fold(0u64, |n, &&b| n << 7 | (b & 0x7F) as u64);
            let Some(frame) = src.array::<4>(10 + size)? else { return Ok(None) };
            if &frame == b"fLaC" {
                "Audio: FLAC"
            } else {
                // Padding after the tag is common, and ID3 is an MP3 format.
                frames(src, 10 + size)?.unwrap_or("Audio: MP3")
            }
        }
        [b'r', b'i', b'f', b'f', 0x2E, 0x91, 0xCF, 0x11, ..] => return wave64(src),
        _ => return Ok(frames(src, 0)?.map(Into::into)),
    };
    Ok(Some(name.into()))
}

/// MPEG sound has no file header, only frames. Two in a row, each where the one
/// before says it ends, are proof enough; one could be any stray bytes.
fn frames(src: &mut Source, at: u64) -> io::Result<Option<&'static str>> {
    let Some((name, size)) = src.array::<6>(at)?.and_then(|head| frame(&head)) else {
        return Ok(None);
    };
    let next = src.array::<6>(at + size)?.and_then(|head| frame(&head));
    Ok(next.is_some_and(|(same, _)| same == name).then_some(name))
}

/// The format and length of the frame that starts with `head`.
fn frame(head: &[u8; 6]) -> Option<(&'static str, u64)> {
    if head[0] != 0xFF || head[1] & 0xE0 != 0xE0 {
        return None;
    }
    if head[1] & 0xF6 == 0xF0 {
        let size = (head[3] as u64 & 3) << 11 | (head[4] as u64) << 3 | head[5] as u64 >> 5;
        return (size >= 7 && head[2] >> 2 & 0xF < 13).then_some(("Audio: AAC", size));
    }
    // Kilobits per second, for MPEG 1 and for the half-rate MPEG 2 and 2.5.
    const RATES: [[u64; 14]; 5] = [
        [32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
        [32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
        [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
        [32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
        [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    ];
    let divide = match head[1] >> 3 & 3 {
        0b11 => 1,
        0b10 => 2,
        0b00 => 4,
        _ => return None,
    };
    let full = divide == 1;
    let layer = 4 - (head[1] >> 1 & 3);
    let table = match (layer, full) {
        (1, true) => 0,
        (2, true) => 1,
        (3, true) => 2,
        (1, false) => 3,
        (2 | 3, false) => 4,
        _ => return None,
    };
    let rate = RATES[table].get((head[2] >> 4).checked_sub(1)? as usize)? * 1000;
    let hertz = [44_100, 48_000, 32_000].get((head[2] >> 2 & 3) as usize)? / divide;
    let padding = head[2] as u64 >> 1 & 1;
    let size = match layer {
        1 => (12 * rate / hertz + padding) * 4,
        3 if !full => 72 * rate / hertz + padding,
        _ => 144 * rate / hertz + padding,
    };
    Some((if layer == 3 { "Audio: MP3" } else { "Audio: MPEG" }, size))
}

/// Sony Wave64: WAV with 16-byte names and 8-byte sizes, aligned to 8 bytes.
fn wave64(src: &mut Source) -> io::Result<Option<String>> {
    let mut at = 40;
    for _ in 0..1000 {
        let Some(name) = src.array::<4>(at)? else { break };
        let Some(size) = src.array::<8>(at + 16)? else { break };
        if &name == b"fmt " {
            let tag = src.array::<2>(at + 24)?;
            return Ok(tag.map(|tag| super::riff::wave_format(u16::from_le_bytes(tag))));
        }
        let size = u64::from_le_bytes(size);
        if size < 24 {
            break;
        }
        at = at.saturating_add(size).saturating_add(7) & !7;
    }
    Ok(None)
}

fn ogg(src: &mut Source) -> io::Result<Option<String>> {
    // Each track opens with its own page, so a movie's theora page may come second.
    let start = src.read_up_to(0, 512)?;
    let has = |mark: &[u8]| find(start, mark).is_some();
    let name = if has(b"\x80theora") {
        "Theora"
    } else if has(b"OpusHead") {
        "Audio: Opus"
    } else if has(b"\x01vorbis") {
        "Audio: Vorbis"
    } else if has(b"\x7FFLAC") {
        "Audio: FLAC"
    } else {
        return Ok(None);
    };
    Ok(Some(name.into()))
}
