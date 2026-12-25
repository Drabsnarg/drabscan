//! MKV and WebM (RFC 9559): elements with variable-length ids and sizes.

use super::details::{Details, Picture, Sound, usual};
use super::{Tracks, bits, fourcc, source::Source, unlisted};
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

const INFO: u32 = 0x1549_A966;
/// More than any real file has.
const MAX_TRACKS: usize = 256;

/// A whole number of up to eight bytes, big end first.
fn whole(src: &mut Source, parent: &Element, id: u32) -> io::Result<Option<u64>> {
    let Some(e) = child(src, parent.body, parent.end, id)? else { return Ok(None) };
    let bytes = bytes(src, Some(e))?;
    Ok((1..=8).contains(&bytes.len()).then(|| bytes.iter().fold(0, |n, &b| n << 8 | b as u64)))
}

/// A number with decimals, of four or eight bytes.
fn float(src: &mut Source, parent: &Element, id: u32) -> io::Result<Option<f64>> {
    let e = child(src, parent.body, parent.end, id)?;
    let bytes = bytes(src, e)?;
    Ok(match *bytes {
        [a, b, c, d] => Some(f32::from_be_bytes([a, b, c, d]).into()),
        _ => bytes.try_into().ok().map(f64::from_be_bytes),
    })
}

fn text(src: &mut Source, parent: &Element, id: u32) -> io::Result<Option<String>> {
    let e = child(src, parent.body, parent.end, id)?;
    let bytes = bytes(src, e)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_end_matches('\0');
    Ok((!text.is_empty()).then(|| text.into()))
}

pub fn details(src: &mut Source) -> io::Result<Option<Details>> {
    let len = src.len();
    let Some(header) = element_at(src, 0, len)? else { return Ok(None) };
    let webm = text(src, &header, 0x4282)?.as_deref() == Some("webm");
    let Some(segment) = child(src, 0, len, SEGMENT)? else { return Ok(None) };
    let mut found =
        Details { container: if webm { "WebM" } else { "Matroska" }, ..Default::default() };
    if let Some(info) = child(src, segment.body, segment.end, INFO)? {
        // Billionths of a second to a tick; a million when it is not said.
        let tick = whole(src, &info, 0x2A_D7B1)?.unwrap_or(1_000_000);
        found.seconds = float(src, &info, 0x4489)?.map(|ticks| ticks * tick as f64 / 1e9);
    }
    let Some(list) = child(src, segment.body, segment.end, TRACKS)? else { return Ok(None) };
    let mut at = list.body;
    for _ in 0..MAX_TRACKS {
        let Some(entry) = child(src, at, list.end, TRACK_ENTRY)? else { break };
        at = entry.end;
        let id = child(src, entry.body, entry.end, CODEC_ID)?;
        let id = bytes(src, id)?;
        match whole(src, &entry, TRACK_TYPE)? {
            Some(1) if found.picture.is_none() => found.picture = Some(picture(src, &entry, &id)?),
            Some(2) => found.sounds.push(sound(src, &entry, &id)?),
            _ => {}
        }
    }
    Ok(Some(found))
}

fn picture(src: &mut Source, entry: &Element, id: &[u8]) -> io::Result<Picture> {
    let private = child(src, entry.body, entry.end, CODEC_PRIVATE)?;
    let private = bytes(src, private)?;
    let mut picture = Picture { codec: video(id, &private), ..Default::default() };
    picture.rate = whole(src, entry, 0x23_E383)?.map(|frame| usual(1e9 / frame as f64));
    if let Some(about) = child(src, entry.body, entry.end, 0xE0)? {
        let (width, height) = (whole(src, &about, 0xB0)?, whole(src, &about, 0xBA)?);
        picture.size =
            width.zip(height).and_then(|(w, h)| Some((w.try_into().ok()?, h.try_into().ok()?)));
        picture.interlaced = match whole(src, &about, 0x9A)? {
            Some(1) => Some(true),
            Some(2) => Some(false),
            _ => None,
        };
        if let Some(colour) = child(src, about.body, about.end, 0x55B0)? {
            let mut code = |id| {
                let code = whole(src, &colour, id)?;
                Ok::<u16, io::Error>(code.and_then(|c| c.try_into().ok()).unwrap_or(0))
            };
            (picture.colour.primaries, picture.colour.transfer) = (code(0x55BB)?, code(0x55BA)?);
            picture.bits = u8::try_from(code(0x55B2)?).ok().filter(|&bits| bits > 0);
        }
    }
    let setup = match id.trim_ascii_end() {
        b"V_MPEG4/ISO/AVC" => bits::avc_record(&private),
        b"V_MPEGH/ISO/HEVC" => bits::hevc_record(&private),
        b"V_AV1" => bits::av1_record(&private),
        _ => None,
    };
    picture.learn(setup.unwrap_or_default());
    Ok(picture)
}

fn sound(src: &mut Source, entry: &Element, id: &[u8]) -> io::Result<Sound> {
    let mut sound = Sound { codec: audio(id), ..Default::default() };
    // English when it is not said, which mostly means that nobody asked.
    sound.language = text(src, entry, 0x22_B59C)?.filter(|word| {
        word != "und"
            && word.len() <= 12
            && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    if let Some(about) = child(src, entry.body, entry.end, 0xE1)? {
        let mut small =
            |id| Ok::<_, io::Error>(whole(src, &about, id)?.and_then(|n| n.try_into().ok()));
        (sound.channels, sound.bits) = (small(0x9F)?, small(0x6264)?);
        sound.hertz = float(src, &about, 0xB5)?.map(|h| h as u32);
    }
    Ok(sound)
}
