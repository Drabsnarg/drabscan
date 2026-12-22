//! MPEG transport streams (.ts, .m2ts, .mts) and program streams (.mpg, .vob).

use super::{Tracks, find, source::Source};
use std::io;

const SEARCH: u64 = 1024 * 1024;

pub fn probe(src: &mut Source) -> io::Result<Option<String>> {
    if let Some((first, stride)) = packets(src)? {
        return transport(src, first, stride);
    }
    match src.array::<4>(0)? {
        Some([0, 0, 1, 0xBA | 0xB3]) => program(src),
        _ => Ok(None),
    }
}

/// Transport packets are 188 bytes and start with 0x47. Cameras and Blu-ray
/// put a 4-byte time in front of each.
fn packets(src: &mut Source) -> io::Result<Option<(u64, u64)>> {
    let start = src.read_up_to(0, 192 * 6)?;
    for stride in [188, 192] {
        for first in 0..stride {
            let mut marks = start.iter().skip(first).step_by(stride);
            if marks.len() >= 5 && marks.all(|&b| b == 0x47) {
                return Ok(Some((first as u64, stride as u64)));
            }
        }
    }
    Ok(None)
}

fn transport(src: &mut Source, first: u64, stride: u64) -> io::Result<Option<String>> {
    let mut program_map = None;
    let mut at = first;
    while at < SEARCH {
        let Some(packet) = src.array::<188>(at)? else { break };
        at += stride;
        let starts_section = packet[1] & 0x40 != 0;
        let pid = u16::from_be_bytes([packet[1] & 0x1F, packet[2]]);
        if packet[0] != 0x47 || !starts_section || packet[3] & 0x10 == 0 {
            continue;
        }
        let skip = if packet[3] & 0x20 != 0 { 1 + packet[4] as usize } else { 0 };
        let Some(payload) = packet.get(4 + skip..) else { continue };
        let Some(section) = payload.first().and_then(|&p| payload.get(1 + p as usize..)) else {
            continue;
        };
        if pid == 0 && program_map.is_none() {
            // Program 0 points at network information instead of a program.
            program_map = section.get(8..).unwrap_or(&[]).as_chunks::<4>().0.iter().find_map(|p| {
                (p[0] != 0 || p[1] != 0).then(|| u16::from_be_bytes([p[2] & 0x1F, p[3]]))
            });
        } else if Some(pid) == program_map {
            return Ok(streams(section));
        }
    }
    Ok(None)
}

fn streams(section: &[u8]) -> Option<String> {
    let length = u16::from_be_bytes([section.get(1)? & 0x0F, *section.get(2)?]) as usize;
    // The last four bytes are a checksum.
    let section = &section[..section.len().min((3 + length).saturating_sub(4))];
    let info = u16::from_be_bytes([section.get(10)? & 0x0F, *section.get(11)?]) as usize;
    let mut tracks = Tracks::default();
    let mut other = None;
    let mut rest = section.get(12 + info..)?;
    while let [kind, _, _, high, low, ..] = *rest {
        let (slot, name) = match kind {
            0x01 => (&mut tracks.video, "MPEG-1"),
            0x02 => (&mut tracks.video, "MPEG-2"),
            0x10 => (&mut tracks.video, "MPEG-4 Visual"),
            0x1B | 0x20 => (&mut tracks.video, "H.264"),
            0x21 => (&mut tracks.video, "JPEG 2000"),
            0x24 => (&mut tracks.video, "HEVC (H.265)"),
            0x33 => (&mut tracks.video, "VVC (H.266)"),
            0xEA => (&mut tracks.video, "VC-1"),
            0x03 | 0x04 => (&mut tracks.audio, "Audio: MPEG"),
            0x0F | 0x11 => (&mut tracks.audio, "Audio: AAC"),
            0x80 => (&mut tracks.audio, "Audio: PCM"),
            0x81 | 0x87 => (&mut tracks.audio, "Audio: Dolby Digital"),
            _ => (&mut other, ""),
        };
        slot.get_or_insert_with(|| name.into());
        let info = u16::from_be_bytes([high & 0x0F, low]) as usize;
        rest = rest.get(5 + info..).unwrap_or(&[]);
    }
    tracks.label()
}

fn program(src: &mut Source) -> io::Result<Option<String>> {
    let mut at = 0;
    while at < SEARCH {
        let part = src.read_up_to(at, 64 * 1024)?;
        if part.len() < 16 {
            break;
        }
        // A packet of video whose content opens the way H.264 does.
        let h264 = part.windows(4).enumerate().any(|(at, code)| {
            let [0, 0, 1, 0xE0..=0xEF] = code else { return false };
            let skip = part.get(at + 8).map_or(0, |&more| 9 + more as usize);
            match part.get(at + skip..).unwrap_or(&[]) {
                [0, 0, 1, kind, ..] | [0, 0, 0, 1, kind, ..] => matches!(kind, 0x09 | 0x27 | 0x67),
                _ => false,
            }
        });
        if h264 {
            return Ok(Some("H.264".into()));
        }
        if let Some(found) = find(part, &[0, 0, 1, 0xB3]) {
            // MPEG-2 follows its sequence header with an extension. MPEG-1 has none.
            let header = src.read_up_to(at + found as u64, 256)?;
            let mpeg2 = find(header, &[0, 0, 1, 0xB5]).is_some();
            return Ok(Some(if mpeg2 { "MPEG-2" } else { "MPEG-1" }.into()));
        }
        at += part.len() as u64 - 3;
    }
    Ok(None)
}
