//! MPEG transport streams (.ts, .m2ts, .mts) and program streams (.mpg, .vob).

use super::details::{Details, Picture, Sound};
use super::{Tracks, bits, find, source::Source};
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
    Ok(program_map(src, first, stride)?.and_then(|section| streams(&section)))
}

/// The table that lists the streams.
fn program_map(src: &mut Source, first: u64, stride: u64) -> io::Result<Option<Vec<u8>>> {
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
            return Ok(Some(section.to_vec()));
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

/// How much is looked through at the end for the last picture's time.
const TAIL: u64 = 1024 * 1024;
/// Enough of the picture stream to hold its setup data.
const PICTURE: usize = 256 * 1024;

pub fn details(src: &mut Source) -> io::Result<Option<Details>> {
    if let Some((first, stride)) = packets(src)? {
        return transport_details(src, first, stride);
    }
    match src.array::<4>(0)? {
        Some([0, 0, 1, 0xBA | 0xB3]) => program_details(src),
        Some([0x1F, 0x07, 0x00, _]) => dv(src),
        _ => Ok(None),
    }
}

fn transport_details(src: &mut Source, first: u64, stride: u64) -> io::Result<Option<Details>> {
    let Some(section) = program_map(src, first, stride)? else { return Ok(None) };
    let mut found = Details { container: "MPEG-TS", ..Default::default() };
    let mut watched = None;
    // Each entry of the table names one stream; asked one at a time, the names
    // are the same ones a scan gives.
    for (kind, pid) in entries(&section) {
        let alone = |kind| {
            let mut one = section[..12].to_vec();
            (one[1], one[2]) = (0, 18);
            (one[10], one[11]) = (0, 0);
            one.extend([kind, 0, 0, 0, 0, 0, 0, 0, 0]);
            streams(&one)
        };
        let Some(codec) = alone(kind).filter(|c| !c.is_empty()) else { continue };
        if codec.starts_with("Audio: ") {
            found.sounds.push(Sound { codec, ..Default::default() });
            watched = watched.or(Some(pid));
        } else if found.picture.is_none() {
            found.picture = Some(Picture { codec, ..Default::default() });
            watched = Some(pid);
        }
    }
    let Some(pid) = watched else { return Ok(Some(found)) };
    let (stream, start) = stream(src, first, first + SEARCH, stride, pid)?;
    if let Some(picture) = &mut found.picture {
        picture.learn(setup(&stream, &picture.codec).unwrap_or_default());
    }
    let len = src.len();
    let tail = len.saturating_sub(TAIL).saturating_sub(first).div_ceil(stride) * stride + first;
    let (_, end) = self::stream(src, tail, len, stride, pid)?;
    found.seconds = between(start, end);
    Ok(Some(found))
}

/// The kind and packet number of each stream in a program map.
fn entries(section: &[u8]) -> Vec<(u8, u16)> {
    let mut list = Vec::new();
    if section.len() < 12 {
        return list;
    }
    let length = u16::from_be_bytes([section[1] & 0x0F, section[2]]) as usize;
    let section = &section[..section.len().min((3 + length).saturating_sub(4))];
    let info = match section.get(10..12) {
        Some(b) => u16::from_be_bytes([b[0] & 0x0F, b[1]]) as usize,
        None => return list,
    };
    let mut rest = section.get(12 + info..).unwrap_or(&[]);
    while let [kind, a, b, high, low, ..] = *rest {
        list.push((kind, u16::from_be_bytes([a & 0x1F, b])));
        let info = u16::from_be_bytes([high & 0x0F, low]) as usize;
        rest = rest.get(5 + info..).unwrap_or(&[]);
    }
    list
}

/// The first and last time stamped on a picture or sound, in 1/90,000 seconds.
type Times = Option<(u64, u64)>;

fn stamp(times: Times, new: Option<u64>) -> Times {
    match (times, new) {
        // Pictures are stored out of order, so neither is simply the first one.
        (Some((low, high)), Some(new)) => Some((low.min(new), high.max(new))),
        (times, new) => times.or(new.map(|new| (new, new))),
    }
}

/// The start of what one stream carries, and the times in it.
fn stream(
    src: &mut Source,
    mut at: u64,
    end: u64,
    stride: u64,
    pid: u16,
) -> io::Result<(Vec<u8>, Times)> {
    let (mut held, mut times) = (Vec::new(), None);
    while at < end {
        let Some(packet) = src.array::<188>(at)? else { break };
        at += stride;
        let this = u16::from_be_bytes([packet[1] & 0x1F, packet[2]]);
        if packet[0] != 0x47 || this != pid || packet[3] & 0x10 == 0 {
            continue;
        }
        let skip = if packet[3] & 0x20 != 0 { 1 + packet[4] as usize } else { 0 };
        let Some(payload) = packet.get(4 + skip..) else { continue };
        if packet[1] & 0x40 != 0 {
            times = stamp(times, presented(payload));
        }
        if held.len() < PICTURE {
            held.extend_from_slice(payload);
        }
    }
    Ok((held, times))
}

/// When the content of a packet is to be shown, from its header.
fn presented(packet: &[u8]) -> Option<u64> {
    let [0, 0, 1, _, _, _, _, flags, _, a, b, c, d, e, ..] = *packet else { return None };
    if flags & 0x80 == 0 || a & 1 == 0 || c & 1 == 0 || e & 1 == 0 {
        return None;
    }
    let [a, b, c, d, e] = [a, b, c, d, e].map(u64::from);
    Some((a >> 1 & 7) << 30 | b << 22 | (c >> 1) << 15 | d << 7 | e >> 1)
}

fn between(start: Times, end: Times) -> Option<f64> {
    const WRAP: u64 = 1 << 33;
    let ticks = (end?.1 + WRAP - start?.0) % WRAP;
    // The clock starts over after a day. Half of one means it was set back.
    (ticks > 0 && ticks < WRAP / 2).then(|| ticks as f64 / 90_000.0)
}

/// The codec's own setup data, wherever in the stream it first comes.
fn setup(stream: &[u8], codec: &str) -> Option<bits::Setup> {
    if codec.starts_with("MPEG-") {
        let header = stream.get(find(stream, &[0, 0, 1, 0xB3])?..)?;
        return bits::mpeg_sequence(&header[..header.len().min(256)]);
    }
    if codec != "H.264" {
        return None;
    }
    let mut starts = stream.windows(4).enumerate().filter(|(_, w)| w[..3] == [0, 0, 1]);
    starts.find_map(|(at, w)| {
        // The top bit is always 0; packet headers have it set.
        (w[3] & 0x9F == 7).then(|| bits::sequence(&stream[at + 3..])).flatten()
    })
}

fn program_details(src: &mut Source) -> io::Result<Option<Details>> {
    let Some(codec) = program(src)? else { return Ok(None) };
    let bare = src.array::<4>(0)? == Some([0, 0, 1, 0xB3]);
    let mut picture = Picture { codec, ..Default::default() };
    let mut at = 0;
    while at < SEARCH {
        let part = src.read_up_to(at, 64 * 1024)?;
        if let Some(setup) = setup(part, &picture.codec) {
            picture.learn(setup);
            break;
        }
        if part.len() < 1024 {
            break;
        }
        // The next part repeats a little, so that nothing is cut in two.
        at += part.len() as u64 - 512;
    }
    let container = if bare { "MPEG video" } else { "MPEG-PS" };
    let start = shown(src, 0, SEARCH)?;
    let len = src.len();
    let end = shown(src, len.saturating_sub(TAIL), len)?;
    let seconds = between(start, end);
    Ok(Some(Details { container, seconds, picture: Some(picture), ..Default::default() }))
}

/// The times on the packets of picture between two places.
fn shown(src: &mut Source, mut at: u64, end: u64) -> io::Result<Times> {
    let mut times = None;
    while at < end {
        let part = src.read_up_to(at, 64 * 1024)?;
        for (place, code) in part.windows(4).enumerate() {
            if matches!(code, [0, 0, 1, 0xE0..=0xEF]) {
                times = stamp(times, presented(&part[place..]));
            }
        }
        if part.len() < 1024 {
            break;
        }
        at += part.len() as u64 - 16;
    }
    Ok(times)
}

/// Raw DV has frames of one size, and one bit that says which.
fn dv(src: &mut Source) -> io::Result<Option<Details>> {
    let Some([_, _, _, system]) = src.array::<4>(0)? else { return Ok(None) };
    let (frame, height, rate) = match system & 0x80 {
        0 => (120_000, 480, 30_000.0 / 1001.0),
        _ => (144_000, 576, 25.0),
    };
    // The professional kinds of DV use two or four such frames for a picture.
    if src.len() > frame && src.array::<3>(frame)? != Some([0x1F, 0x07, 0x00]) {
        return Ok(None);
    }
    let picture = Picture {
        codec: "DV".into(),
        size: Some((720, height)),
        rate: Some(rate),
        ..Default::default()
    };
    Ok(Some(Details {
        container: "DV",
        seconds: Some((src.len() / frame) as f64 / rate),
        picture: Some(picture),
        ..Default::default()
    }))
}
