//! MOV, MP4 and their relatives (ISO/IEC 14496-12): nested, length-prefixed boxes.

use super::details::{Details, Picture, Sound, usual};
use super::{Tracks, bits, fourcc, source::Source};
use std::io;

const MAX_BOXES: usize = 20_000;

pub fn looks_like(head: &[u8]) -> bool {
    matches!(
        &head[4..8],
        b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip" | b"pnot" | b"styp" | b"uuid"
    )
}

struct Atom {
    kind: [u8; 4],
    body: u64,
    end: u64,
}

fn atom_at(src: &mut Source, at: u64, limit: u64) -> io::Result<Option<Atom>> {
    if at.saturating_add(8) > limit {
        return Ok(None);
    }
    let Some(head) = src.array::<8>(at)? else { return Ok(None) };
    let kind = [head[4], head[5], head[6], head[7]];
    let short = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64;
    let (header, size) = match short {
        0 => (8, limit - at),
        1 => match src.array::<8>(at + 8)? {
            Some(long) => (16, u64::from_be_bytes(long)),
            None => return Ok(None),
        },
        n => (8, n),
    };
    if size < header || at + header > limit {
        return Ok(None);
    }
    Ok(Some(Atom { kind, body: at + header, end: at.saturating_add(size).min(limit) }))
}

/// The first box called `kind` between `at` and `limit`.
fn child(src: &mut Source, mut at: u64, limit: u64, kind: &[u8; 4]) -> io::Result<Option<Atom>> {
    for _ in 0..MAX_BOXES {
        match atom_at(src, at, limit)? {
            Some(atom) if &atom.kind == kind => return Ok(Some(atom)),
            Some(atom) => at = atom.end,
            None => break,
        }
    }
    Ok(None)
}

fn descend(src: &mut Source, from: &Atom, path: &[&[u8; 4]]) -> io::Result<Option<Atom>> {
    let mut here = Atom { ..*from };
    for kind in path {
        match child(src, here.body, here.end, kind)? {
            Some(next) => here = next,
            None => return Ok(None),
        }
    }
    Ok(Some(here))
}

pub fn probe(src: &mut Source) -> io::Result<Option<String>> {
    let len = src.len();
    let Some(moov) = child(src, 0, len, b"moov")? else { return Ok(None) };
    let mut tracks = Tracks::default();
    let mut at = moov.body;
    while let Some(trak) = child(src, at, moov.end, b"trak")? {
        at = trak.end;
        let Some(mdia) = descend(src, &trak, &[b"mdia"])? else { continue };
        let Some(hdlr) = descend(src, &mdia, &[b"hdlr"])? else { continue };
        let Some(handler) = src.array::<4>(hdlr.body + 8)? else { continue };
        let slot = match &handler {
            b"vide" if tracks.video.is_none() => &mut tracks.video,
            b"soun" if tracks.audio.is_none() => &mut tracks.audio,
            _ => continue,
        };
        let Some(stsd) = descend(src, &mdia, &[b"minf", b"stbl", b"stsd"])? else { continue };
        // Version, flags and entry count come before the first description.
        let Some(entry) = atom_at(src, stsd.body + 8, stsd.end)? else { continue };
        let size = (entry.end - entry.body).min(4096) as usize;
        let details = src.read_up_to(entry.body, size)?;
        *slot = Some(match &handler {
            b"vide" => fourcc::video(entry.kind, details),
            _ => fourcc::audio(entry.kind, details),
        });
        if tracks.video.is_some() {
            break;
        }
    }
    Ok(tracks.label())
}

/// The codec number inside an `esds` box, which `mp4v` and `mp4a` tracks use.
pub fn object_type(entry: &[u8]) -> Option<u8> {
    let mut bytes = entry[super::find(entry, b"esds")? + 4..].iter().copied().skip(4);
    // Descriptor: a type, a length of up to four 7-bit bytes, then its contents.
    fn open(bytes: &mut impl Iterator<Item = u8>, kind: u8) -> Option<()> {
        if bytes.next()? != kind {
            return None;
        }
        for _ in 0..4 {
            if bytes.next()? & 0x80 == 0 {
                break;
            }
        }
        Some(())
    }
    open(&mut bytes, 0x03)?;
    // Two id bytes, then flags. Any optional field would shift what follows.
    if bytes.nth(2)? & 0xE0 != 0 {
        return None;
    }
    open(&mut bytes, 0x04)?;
    bytes.next()
}

/// Everything the index of a movie says about it.
pub fn details(src: &mut Source) -> io::Result<Option<Details>> {
    let len = src.len();
    let Some(moov) = child(src, 0, len, b"moov")? else { return Ok(None) };
    let brand = match child(src, 0, len.min(64), b"ftyp")? {
        Some(ftyp) => src.array::<4>(ftyp.body)?,
        None => None,
    };
    let mut found = Details {
        // Only QuickTime's own files may leave the brand out.
        container: if brand.is_none_or(|b| &b == b"qt  ") { "MOV" } else { "MP4" },
        seconds: length(src, &moov)?,
        ..Default::default()
    };
    let mut at = moov.body;
    for _ in 0..MAX_TRACKS {
        let Some(trak) = child(src, at, moov.end, b"trak")? else { break };
        at = trak.end;
        let Some(track) = track(src, &trak)? else { continue };
        match &track.handler {
            b"vide" if found.picture.is_none() => {
                found.picture = Some(picture(src, &trak, &track)?);
                found.seconds = found.seconds.or(track.seconds());
            }
            b"soun" => {
                found.sounds.push(sound(src, &track)?);
                found.seconds = found.seconds.or(track.seconds());
            }
            b"tmcd" if found.timecode.is_none() => found.timecode = timecode(src, &track)?,
            _ => {}
        }
    }
    Ok(Some(found))
}

/// More than any camera or recorder writes.
const MAX_TRACKS: usize = 256;

/// The parts of a track that the rest is read from.
struct Track {
    handler: [u8; 4],
    ticks: u32,
    duration: u64,
    language: Option<String>,
    table: Atom,
    /// The first sample description: its code is the codec.
    entry: Atom,
}

impl Track {
    fn seconds(&self) -> Option<f64> {
        (self.ticks > 0 && self.duration > 0).then(|| self.duration as f64 / self.ticks as f64)
    }
}

/// Ticks per second and duration, from a box that comes in two versions.
fn times(src: &mut Source, body: u64) -> io::Result<Option<(u32, u64, u64)>> {
    let Some([version]) = src.array::<1>(body)? else { return Ok(None) };
    let long = version == 1;
    let ticks = src.array::<4>(body + if long { 20 } else { 12 })?;
    let duration = if long {
        src.array::<8>(body + 24)?.map(u64::from_be_bytes)
    } else {
        src.array::<4>(body + 16)?.map(|b| u32::from_be_bytes(b).into())
    };
    // All ones is "unknown".
    let duration = duration.filter(|&d| d != u64::MAX && (long || d != u64::from(u32::MAX)));
    Ok(ticks
        .map(|t| (u32::from_be_bytes(t), duration.unwrap_or(0), body + if long { 32 } else { 20 })))
}

fn length(src: &mut Source, moov: &Atom) -> io::Result<Option<f64>> {
    let Some(mvhd) = descend(src, moov, &[b"mvhd"])? else { return Ok(None) };
    let Some((ticks, mut duration, _)) = times(src, mvhd.body)? else { return Ok(None) };
    // A movie written in fragments has its length elsewhere, if at all.
    if duration == 0
        && let Some(mehd) = descend(src, moov, &[b"mvex", b"mehd"])?
    {
        duration = match src.array::<1>(mehd.body)? {
            Some([1]) => src.array::<8>(mehd.body + 4)?.map_or(0, u64::from_be_bytes),
            _ => src.array::<4>(mehd.body + 4)?.map_or(0, |b| u32::from_be_bytes(b).into()),
        };
    }
    Ok((ticks > 0 && duration > 0).then(|| duration as f64 / ticks as f64))
}

fn track(src: &mut Source, trak: &Atom) -> io::Result<Option<Track>> {
    let Some(mdia) = descend(src, trak, &[b"mdia"])? else { return Ok(None) };
    let Some(hdlr) = descend(src, &mdia, &[b"hdlr"])? else { return Ok(None) };
    let Some(handler) = src.array::<4>(hdlr.body + 8)? else { return Ok(None) };
    let Some(mdhd) = descend(src, &mdia, &[b"mdhd"])? else { return Ok(None) };
    let Some((ticks, duration, after)) = times(src, mdhd.body)? else { return Ok(None) };
    let language = src.array::<2>(after)?.and_then(language);
    let Some(table) = descend(src, &mdia, &[b"minf", b"stbl"])? else { return Ok(None) };
    let Some(stsd) = descend(src, &table, &[b"stsd"])? else { return Ok(None) };
    let Some(entry) = atom_at(src, stsd.body + 8, stsd.end)? else { return Ok(None) };
    Ok(Some(Track { handler, ticks, duration, language, table, entry }))
}

/// Three letters of five bits each. Old QuickTime files have a number instead.
fn language(packed: [u8; 2]) -> Option<String> {
    let packed = u16::from_be_bytes(packed);
    let letters = [packed >> 10 & 31, packed >> 5 & 31, packed & 31];
    if packed < 0x400 || letters.iter().any(|l| !(1..=26).contains(l)) {
        return None;
    }
    let word: String = letters.iter().map(|&l| char::from(0x60 + l as u8)).collect();
    (word != "und").then_some(word)
}

fn picture(src: &mut Source, trak: &Atom, track: &Track) -> io::Result<Picture> {
    let entry = &track.entry;
    let head = src.read_up_to(entry.body, (entry.end - entry.body).min(4096) as usize)?.to_vec();
    let number = |at: usize| Some(u16::from_be_bytes([*head.get(at)?, *head.get(at + 1)?]));
    let mut picture = Picture {
        codec: fourcc::video(entry.kind, &head),
        size: number(24).zip(number(26)).map(|(w, h)| (w.into(), h.into())),
        turned: turned(src, trak)?,
        ..Default::default()
    };
    // The codec's own setup and other notes come after the fixed fields.
    let mut at = entry.body.saturating_add(78);
    for _ in 0..64 {
        let Some(note) = atom_at(src, at, entry.end)? else { break };
        at = note.end;
        let body = src.read_up_to(note.body, (note.end - note.body).min(1024) as usize)?;
        match &note.kind {
            b"avcC" => picture.learn(bits::avc_record(body).unwrap_or_default()),
            b"hvcC" => picture.learn(bits::hevc_record(body).unwrap_or_default()),
            b"av1C" => picture.learn(bits::av1_record(body).unwrap_or_default()),
            b"dvcC" | b"dvvC" | b"dvwC" => picture.colour.dolby_vision = true,
            b"colr" => {
                if let [b'n', b'c', b'l', b'x' | b'c', p0, p1, t0, t1, ..] = *body {
                    // This one is what players go by, whatever the codec says.
                    picture.colour.primaries = u16::from_be_bytes([p0, p1]);
                    picture.colour.transfer = u16::from_be_bytes([t0, t1]);
                }
            }
            b"fiel" => {
                picture.interlaced = match body.first() {
                    Some(1) => Some(false),
                    Some(2) => Some(true),
                    _ => picture.interlaced,
                }
            }
            _ => {}
        }
    }
    if let Some((rate, varies)) = frame_rate(src, track)? {
        (picture.rate, picture.rate_varies) = (Some(rate), varies);
    }
    Ok(picture)
}

/// Frames per second, and whether that is only an average. The table counts
/// how many frames in a row last how long.
fn frame_rate(src: &mut Source, track: &Track) -> io::Result<Option<(f64, bool)>> {
    let Some(stts) = descend(src, &track.table, &[b"stts"])? else { return Ok(None) };
    let runs = (stts.end - stts.body).min(8 + 8 * 4096) as usize;
    let runs = src.read_up_to(stts.body, runs)?.get(8..).unwrap_or(&[]);
    let (mut frames, mut time, mut longest) = (0u64, 0u64, (0, 0));
    for run in runs.as_chunks::<8>().0 {
        let count = u32::from_be_bytes([run[0], run[1], run[2], run[3]]);
        let each = u32::from_be_bytes([run[4], run[5], run[6], run[7]]);
        frames += u64::from(count);
        time = time.saturating_add(u64::from(count) * u64::from(each));
        longest = longest.max((count, each));
    }
    let (count, each) = longest;
    if track.ticks == 0 || time == 0 || each == 0 {
        return Ok(None);
    }
    // The first or last frame is often a little longer or shorter.
    let varies = u64::from(count) + 2 < frames;
    let ticks = f64::from(track.ticks);
    let rate = if varies { ticks * frames as f64 / time as f64 } else { ticks / f64::from(each) };
    Ok(Some((if varies { rate } else { usual(rate) }, varies)))
}

/// How far a phone was turned when it filmed, from the track's matrix.
fn turned(src: &mut Source, trak: &Atom) -> io::Result<u16> {
    let Some(tkhd) = descend(src, trak, &[b"tkhd"])? else { return Ok(0) };
    let skip = if src.array::<1>(tkhd.body)? == Some([1]) { 52 } else { 40 };
    let Some(matrix) = src.array::<20>(tkhd.body + skip)? else { return Ok(0) };
    let part = |at: usize| {
        i32::from_be_bytes([matrix[at], matrix[at + 1], matrix[at + 2], matrix[at + 3]]).signum()
    };
    Ok(match [part(0), part(4), part(12), part(16)] {
        [0, 1, -1, 0] => 90,
        [-1, 0, 0, -1] => 180,
        [0, -1, 1, 0] => 270,
        _ => 0,
    })
}

fn sound(src: &mut Source, track: &Track) -> io::Result<Sound> {
    let entry = &track.entry;
    let head = src.read_up_to(entry.body, (entry.end - entry.body).min(4096) as usize)?;
    let short = |at: usize| Some(u16::from_be_bytes([*head.get(at)?, *head.get(at + 1)?]));
    let long = |at: usize| Some(u32::from_be_bytes(head.get(at..at + 4)?.try_into().ok()?));
    let mut sound = Sound {
        codec: fourcc::audio(entry.kind, head),
        language: track.language.clone(),
        ..Default::default()
    };
    if short(8) == Some(2) {
        // QuickTime's third layout, for many channels or high rates.
        let hertz = head.get(32..40).and_then(|b| b.try_into().ok()).map(f64::from_be_bytes);
        sound.hertz = hertz.map(|h| h as u32);
        sound.channels = long(40);
        sound.bits = long(48);
    } else {
        sound.channels = short(16).map(u32::from);
        sound.hertz = long(24).map(|fixed| fixed >> 16);
        sound.bits = short(18).map(u32::from);
    }
    // These say it in their name, and 16 in the field.
    sound.bits = match &entry.kind {
        b"in24" => Some(24),
        b"in32" | b"fl32" => Some(32),
        b"fl64" => Some(64),
        _ => sound.bits,
    };
    Ok(sound)
}

/// A timecode track holds one number: the frame it starts at.
fn timecode(src: &mut Source, track: &Track) -> io::Result<Option<String>> {
    let Some(about) = src.array::<25>(track.entry.body)? else { return Ok(None) };
    let (drop, base) = (about[15] & 1 != 0, about[24]);
    let place = match descend(src, &track.table, &[b"stco"])? {
        Some(stco) => src.array::<4>(stco.body + 8)?.map(|b| u32::from_be_bytes(b).into()),
        None => match descend(src, &track.table, &[b"co64"])? {
            Some(co64) => src.array::<8>(co64.body + 8)?.map(u64::from_be_bytes),
            None => None,
        },
    };
    let Some(place) = place else { return Ok(None) };
    let start = src.array::<4>(place)?.map(u32::from_be_bytes);
    Ok(start.and_then(|start| super::details::timecode(start.into(), base.into(), drop)))
}
