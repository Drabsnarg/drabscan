//! AVI and WAV: RIFF chunks with little-endian sizes.

use super::{Tracks, fourcc, source::Source};
use std::io;

const MAX_CHUNKS: usize = 20_000;

struct Chunk {
    kind: [u8; 4],
    body: u64,
    end: u64,
}

fn chunk_at(src: &mut Source, at: u64, limit: u64) -> io::Result<Option<Chunk>> {
    if at.saturating_add(8) > limit {
        return Ok(None);
    }
    let Some(h) = src.array::<8>(at)? else { return Ok(None) };
    let size = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as u64;
    let body = at + 8;
    Ok(Some(Chunk { kind: [h[0], h[1], h[2], h[3]], body, end: (body + size).min(limit) }))
}

/// The first `kind` chunk. With `list` set, the first LIST holding that list type.
fn child(
    src: &mut Source,
    mut at: u64,
    limit: u64,
    kind: &[u8; 4],
    list: Option<&[u8; 4]>,
) -> io::Result<Option<Chunk>> {
    for _ in 0..MAX_CHUNKS {
        let Some(mut chunk) = chunk_at(src, at, limit)? else { break };
        at = chunk.end + (chunk.end - chunk.body) % 2;
        if &chunk.kind != kind {
            continue;
        }
        match list {
            None => return Ok(Some(chunk)),
            Some(wanted) if src.array::<4>(chunk.body)?.as_ref() == Some(wanted) => {
                chunk.body = (chunk.body + 4).min(chunk.end);
                return Ok(Some(chunk));
            }
            Some(_) => {}
        }
    }
    Ok(None)
}

pub fn probe(src: &mut Source) -> io::Result<Option<String>> {
    match src.array::<4>(8)?.as_ref() {
        Some(b"WAVE") => wav(src),
        Some(b"AVI ") => avi(src),
        _ => Ok(None),
    }
}

fn wav(src: &mut Source) -> io::Result<Option<String>> {
    let len = src.len();
    let Some(fmt) = child(src, 12, len, b"fmt ", None)? else { return Ok(None) };
    let Some(tag) = src.array::<2>(fmt.body)? else { return Ok(None) };
    Ok(Some(wave_format(u16::from_le_bytes(tag))))
}

pub fn wave_format(tag: u16) -> String {
    let name = match tag {
        0x0001 | 0x0003 | 0xFFFE => "Audio: PCM",
        0x0002 | 0x0011 => "Audio: ADPCM",
        0x0050 => "Audio: MPEG",
        0x0055 => "Audio: MP3",
        0x00FF | 0x1600 | 0x1610 => "Audio: AAC",
        0x0160..=0x0163 => "Audio: Windows Media Audio",
        0x2000 => "Audio: Dolby Digital",
        0x2001 => "Audio: DTS",
        tag => return format!("Audio: Unlisted codec 0x{tag:04X}"),
    };
    name.into()
}

fn avi(src: &mut Source) -> io::Result<Option<String>> {
    let len = src.len();
    let Some(hdrl) = child(src, 12, len, b"LIST", Some(b"hdrl"))? else { return Ok(None) };
    let mut tracks = Tracks::default();
    let mut at = hdrl.body;
    while let Some(strl) = child(src, at, hdrl.end, b"LIST", Some(b"strl"))? {
        at = strl.end;
        let Some(strh) = child(src, strl.body, strl.end, b"strh", None)? else { continue };
        let Some(strf) = child(src, strl.body, strl.end, b"strf", None)? else { continue };
        match src.array::<4>(strh.body)?.as_ref() {
            Some(b"vids") => {
                if let Some(code) = src.array::<4>(strf.body + 16)? {
                    tracks.video = Some(fourcc::video(code, &[]));
                    break;
                }
            }
            // Type 1 DV files hold picture and sound in one interleaved stream.
            Some(b"iavs") => {
                tracks.video = Some("DV".into());
                break;
            }
            Some(b"auds") if tracks.audio.is_none() => {
                if let Some(tag) = src.array::<2>(strf.body)? {
                    tracks.audio = Some(wave_format(u16::from_le_bytes(tag)));
                }
            }
            _ => {}
        }
    }
    Ok(tracks.label())
}
