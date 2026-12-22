//! MKV and WebM (RFC 9559): elements with variable-length ids and sizes.

use super::{Tracks, fourcc, source::Source, unlisted};
use std::io;

const SEGMENT: u32 = 0x1853_8067;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const TRACK_TYPE: u32 = 0x83;
const CODEC_ID: u32 = 0x86;
const CODEC_PRIVATE: u32 = 0x63A2;
const MAX_ELEMENTS: usize = 20_000;

struct Element {
    id: u32,
    body: u64,
    end: u64,
}

fn element_at(src: &mut Source, at: u64, limit: u64) -> io::Result<Option<Element>> {
    if at >= limit {
        return Ok(None);
    }
    let head = src.read_up_to(at, 12)?;
    let Some(&first) = head.first() else { return Ok(None) };
    let id_len = first.leading_zeros() as usize + 1;
    if id_len > 4 || head.len() <= id_len {
        return Ok(None);
    }
    let id = head[..id_len].iter().fold(0, |n, &b| n << 8 | b as u32);
    let first = head[id_len];
    let size_len = first.leading_zeros() as usize + 1;
    if size_len > 8 || head.len() < id_len + size_len {
        return Ok(None);
    }
    let mask = (1u64 << (7 * size_len)) - 1;
    let size = head[id_len..id_len + size_len].iter().fold(0u64, |n, &b| n << 8 | b as u64) & mask;
    let body = at + (id_len + size_len) as u64;
    // All ones means "size unknown", as in a live recording: it runs to the end.
    let end = if size == mask { limit } else { body.saturating_add(size).min(limit) };
    Ok(Some(Element { id, body, end }))
}

fn child(src: &mut Source, mut at: u64, limit: u64, id: u32) -> io::Result<Option<Element>> {
    for _ in 0..MAX_ELEMENTS {
        match element_at(src, at, limit)? {
            Some(e) if e.id == id => return Ok(Some(e)),
            Some(e) => at = e.end,
            None => break,
        }
    }
    Ok(None)
}

fn bytes(src: &mut Source, e: Option<Element>) -> io::Result<Vec<u8>> {
    match e {
        Some(e) => {
            Ok(src.read_up_to(e.body, e.end.saturating_sub(e.body).min(256) as usize)?.to_vec())
        }
        None => Ok(Vec::new()),
    }
}

pub fn probe(src: &mut Source) -> io::Result<Option<String>> {
    let len = src.len();
    let Some(segment) = child(src, 0, len, SEGMENT)? else { return Ok(None) };
    let Some(list) = child(src, segment.body, segment.end, TRACKS)? else { return Ok(None) };
    let mut tracks = Tracks::default();
    let mut at = list.body;
    while let Some(entry) = child(src, at, list.end, TRACK_ENTRY)? {
        at = entry.end;
        let kind = child(src, entry.body, entry.end, TRACK_TYPE)?;
        let kind = bytes(src, kind)?;
        let id = child(src, entry.body, entry.end, CODEC_ID)?;
        let id = bytes(src, id)?;
        let private = child(src, entry.body, entry.end, CODEC_PRIVATE)?;
        let private = bytes(src, private)?;
        match kind.last() {
            Some(1) => {
                tracks.video = Some(video(&id, &private));
                break;
            }
            Some(2) if tracks.audio.is_none() => tracks.audio = Some(audio(&id)),
            _ => {}
        }
    }
    Ok(tracks.label())
}

fn video(id: &[u8], private: &[u8]) -> String {
    let id = String::from_utf8_lossy(id);
    let id = id.trim_end_matches('\0');
    let name = match id {
        "V_MPEG4/ISO/AVC" => "H.264",
        "V_MPEGH/ISO/HEVC" => "HEVC (H.265)",
        "V_MPEGI/ISO/VVC" => "VVC (H.266)",
        "V_AV1" => "AV1",
        "V_VP8" => "VP8",
        "V_VP9" => "VP9",
        "V_MPEG1" => "MPEG-1",
        "V_MPEG2" => "MPEG-2",
        "V_FFV1" => "FFV1",
        "V_MJPEG" => "Motion JPEG",
        "V_THEORA" => "Theora",
        "V_UNCOMPRESSED" => "Uncompressed video",
        // The ProRes flavour sits in the private data as its MOV code.
        "V_PRORES" => match private.first_chunk::<4>() {
            Some(code) => return fourcc::video(*code, &[]),
            None => "ProRes",
        },
        "V_MS/VFW/FOURCC" => match private.get(16..20) {
            Some(code) => return fourcc::video([code[0], code[1], code[2], code[3]], &[]),
            None => "Unlisted codec",
        },
        id if id.starts_with("V_MPEG4") => "MPEG-4 Visual",
        id => return unlisted(id.as_bytes()),
    };
    name.into()
}

fn audio(id: &[u8]) -> String {
    let id = String::from_utf8_lossy(id);
    let id = id.trim_end_matches('\0');
    let name = match id {
        "A_OPUS" => "Audio: Opus",
        "A_VORBIS" => "Audio: Vorbis",
        "A_FLAC" => "Audio: FLAC",
        "A_MPEG/L3" => "Audio: MP3",
        "A_TRUEHD" => "Audio: Dolby TrueHD",
        id if id.starts_with("A_AAC") => "Audio: AAC",
        id if id.starts_with("A_PCM") => "Audio: PCM",
        id if id.starts_with("A_AC3") || id == "A_EAC3" => "Audio: Dolby Digital",
        id if id.starts_with("A_DTS") => "Audio: DTS",
        id => return format!("Audio: {}", unlisted(id.as_bytes())),
    };
    name.into()
}
