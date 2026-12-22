//! Flash video: a run of tags, each holding a piece of picture or sound.

use super::{Tracks, fourcc, source::Source, unlisted};
use std::io;

pub fn probe(src: &mut Source) -> io::Result<Option<String>> {
    let Some(header) = src.array::<4>(5)? else { return Ok(None) };
    let mut tracks = Tracks::default();
    let mut at = u32::from_be_bytes(header) as u64 + 4;
    // Picture and sound alternate, so both turn up within a few tags.
    for _ in 0..100 {
        let Some(tag) = src.array::<4>(at)? else { break };
        let size = u32::from_be_bytes([0, tag[1], tag[2], tag[3]]) as u64;
        let Some(head) = src.array::<5>(at + 11)? else { break };
        match tag[0] & 0x1F {
            9 if size > 0 => {
                tracks.video = Some(video(head));
                break;
            }
            8 if size > 0 && tracks.audio.is_none() => tracks.audio = Some(audio(head[0] >> 4)),
            _ => {}
        }
        at += 11 + size + 4;
    }
    Ok(tracks.label())
}

fn video(head: [u8; 5]) -> String {
    if head[0] & 0x80 != 0 {
        return fourcc::video([head[1], head[2], head[3], head[4]], &[]);
    }
    let name = match head[0] & 0x0F {
        2 => "Sorenson H.263",
        3 | 6 => "Screen video",
        4 | 5 => "VP6",
        7 => "H.264",
        12 => "HEVC (H.265)",
        other => return unlisted(format!("FLV {other}").as_bytes()),
    };
    name.into()
}

fn audio(format: u8) -> String {
    let name = match format {
        0 | 3 => "Audio: PCM",
        1 => "Audio: ADPCM",
        2 | 14 => "Audio: MP3",
        10 => "Audio: AAC",
        11 => "Audio: Speex",
        other => return format!("Audio: {}", unlisted(format!("FLV {other}").as_bytes())),
    };
    name.into()
}
