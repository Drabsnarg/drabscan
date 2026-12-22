//! MOV, MP4 and their relatives (ISO/IEC 14496-12): nested, length-prefixed boxes.

use super::{Tracks, fourcc, source::Source};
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
    if size < header {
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
