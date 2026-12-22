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
                mpeg_frame(&frame).unwrap_or("Audio: MP3")
            }
        }
        _ => return Ok(mpeg_frame(head).map(Into::into)),
    };
    Ok(Some(name.into()))
}

fn mpeg_frame(head: &[u8]) -> Option<&'static str> {
    if head[0] != 0xFF || head[1] & 0xE0 != 0xE0 {
        return None;
    }
    match head[1] >> 1 & 0b11 {
        0b00 if head[1] & 0xF0 == 0xF0 => Some("Audio: AAC"),
        0b01 => Some("Audio: MP3"),
        0b10 | 0b11 => Some("Audio: MPEG"),
        _ => None,
    }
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
