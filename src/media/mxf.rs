//! MXF (SMPTE ST 377-1): a flat run of items, each with a 16-byte key.
//!
//! The header describes every track. Its picture track names the codec with a
//! registered 16-byte label, which is all we need.

use super::details::{Details, Picture, Sound, usual};
use super::{source::Source, unlisted};
use std::io;

const KEY: [u8; 4] = [0x06, 0x0E, 0x2B, 0x34];
/// Files may start with up to 64 KB of something else.
const MAX_RUN_IN: usize = 64 * 1024;
const MAX_ITEMS: usize = 20_000;

const PICTURE_CODING: u16 = 0x3201;
const ESSENCE_CONTAINER: u16 = 0x3004;
/// How a key starts that belongs to a set in the header. Byte 14 says which set.
const SET: [u8; 6] = [0x0D, 0x01, 0x01, 0x01, 0x01, 0x01];

const HEADER: [u8; 14] =
    [0x06, 0x0E, 0x2B, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0D, 0x01, 0x02, 0x01, 0x01, 0x02];

/// Whether `key` starts the picture and sound data, or the next partition.
fn header_is_over(key: &[u8; 16], item: usize) -> bool {
    let essence = key[4..8] == [0x01, 0x02, 0x01, 0x01] && key[8] == 0x0D;
    let partition = key[..13] == HEADER[..13] && matches!(key[13], 0x02..=0x04);
    essence || (partition && item > 0)
}

pub fn probe(src: &mut Source) -> io::Result<Option<String>> {
    let Some(start) = super::find(src.read_up_to(0, MAX_RUN_IN)?, &HEADER) else {
        return Ok(None);
    };
    let mut at = start as u64;
    let mut sound = false;
    for item in 0..MAX_ITEMS {
        let Some((key, body, size)) = item_at(src, at)? else { break };
        let end = body.saturating_add(size);
        if header_is_over(&key, item) {
            break;
        }
        if key[4] == 0x02 && key[5] == 0x53 && key[8..14] == SET {
            match key[14] {
                // Picture descriptors: generic, CDCI, RGBA and MPEG.
                0x27 | 0x28 | 0x29 | 0x51 => {
                    return picture_name(src, body, end).map(Some);
                }
                // Sound descriptors: generic, AES3 and wave.
                0x42 | 0x47 | 0x48 => sound = true,
                _ => {}
            }
        }
        at = end;
    }
    Ok(sound.then(|| "Audio: PCM".into()))
}

fn picture_name(src: &mut Source, body: u64, end: u64) -> io::Result<String> {
    let coding = property(src, body, end, PICTURE_CODING)?;
    let container = property(src, body, end, ESSENCE_CONTAINER)?;
    let known = coding.as_ref().and_then(coding_name);
    if let Some(name) = known.or(container.as_ref().and_then(container_name)) {
        return Ok(name.into());
    }
    Ok(match coding.or(container) {
        Some(label) => {
            let hex: String = label[8..].iter().map(|b| format!("{b:02x}")).collect();
            unlisted(format!("MXF {hex}").as_bytes())
        }
        None => unlisted(&[]),
    })
}

/// Key, start of the value, and its length.
fn item_at(src: &mut Source, at: u64) -> io::Result<Option<([u8; 16], u64, u64)>> {
    let Some(key) = src.array::<16>(at)? else { return Ok(None) };
    if key[..4] != KEY {
        return Ok(None);
    }
    let Some([first]) = src.array::<1>(at + 16)? else { return Ok(None) };
    if first < 0x80 {
        return Ok(Some((key, at + 17, first as u64)));
    }
    let count = (first & 0x7F) as usize;
    let long = src.read_up_to(at + 17, count)?;
    if count == 0 || count > 8 || long.len() < count {
        return Ok(None);
    }
    let size = long.iter().fold(0u64, |n, &b| n << 8 | b as u64);
    Ok(Some((key, at + 17 + count as u64, size)))
}

/// A property of a set in the header. Each is a 2-byte tag, a 2-byte size and a value.
fn property<const N: usize>(
    src: &mut Source,
    mut at: u64,
    end: u64,
    tag: u16,
) -> io::Result<Option<[u8; N]>> {
    for _ in 0..1000 {
        if at.saturating_add(4) > end {
            break;
        }
        let Some([a, b, c, d]) = src.array::<4>(at)? else { break };
        if u16::from_be_bytes([a, b]) == tag {
            // A shorter value than was asked for is not the one that was meant.
            let size = u16::from_be_bytes([c, d]) as usize;
            return if size >= N { src.array::<N>(at + 4) } else { Ok(None) };
        }
        at += 4 + u16::from_be_bytes([c, d]) as u64;
    }
    Ok(None)
}

/// SMPTE picture coding labels: 06.0E.2B.34.04.01.01.xx.04.01.02.(01|02)...
fn coding_name(label: &[u8; 16]) -> Option<&'static str> {
    if label[..4] != KEY || label[8..11] != [0x04, 0x01, 0x02] {
        return None;
    }
    Some(match label[11..16] {
        [0x01, ..] => "Uncompressed video",
        [0x02, 0x01, 0x02, 0x01, _] => "MPEG-2 (IMX)",
        [0x02, 0x01, 0x01..=0x0F, ..] => "MPEG-2",
        [0x02, 0x01, 0x20, ..] => "MPEG-4 Visual",
        [0x02, 0x01, 0x32, 0x21..=0x3F, _] => "H.264 (AVC-Intra)",
        [0x02, 0x01, 0x30..=0x3F, ..] => "H.264",
        [0x02, 0x01, 0x40..=0x4F, ..] => "HEVC (H.265)",
        [0x02, 0x02, ..] => "DV",
        [0x02, 0x03, 0x01, ..] => "JPEG 2000",
        [0x02, 0x03, 0x06, 0x01, _] => "ProRes 422 Proxy",
        [0x02, 0x03, 0x06, 0x02, _] => "ProRes 422 LT",
        [0x02, 0x03, 0x06, 0x03, _] => "ProRes 422",
        [0x02, 0x03, 0x06, 0x04, _] => "ProRes 422 HQ",
        [0x02, 0x03, 0x06, 0x05, _] => "ProRes 4444",
        [0x02, 0x03, 0x06, 0x06, _] => "ProRes 4444 XQ",
        [0x02, 0x71, 0x24, ..] => "DNxHR 444",
        [0x02, 0x71, 0x25, ..] => "DNxHR HQX",
        [0x02, 0x71, 0x26, ..] => "DNxHR HQ",
        [0x02, 0x71, 0x27, ..] => "DNxHR SQ",
        [0x02, 0x71, 0x28, ..] => "DNxHR LB",
        [0x02, 0x71, ..] => "DNxHD",
        _ => return None,
    })
}

/// SMPTE container labels, for files that leave the picture coding out.
fn container_name(label: &[u8; 16]) -> Option<&'static str> {
    if label[..4] != KEY || label[8..13] != [0x0D, 0x01, 0x03, 0x01, 0x02] {
        return None;
    }
    Some(match label[13] {
        0x01 => "MPEG-2 (IMX)",
        0x02 => "DV",
        0x04 => "MPEG-2",
        0x05 => "Uncompressed video",
        0x0C => "JPEG 2000",
        0x10 => "H.264",
        0x11 => "DNxHD",
        0x1C => "ProRes",
        _ => return None,
    })
}

/// More than any real file has.
const MAX_TRACKS: usize = 256;

pub fn details(src: &mut Source) -> io::Result<Option<Details>> {
    let Some(start) = super::find(src.read_up_to(0, MAX_RUN_IN)?, &HEADER) else {
        return Ok(None);
    };
    let mut found = Details { container: "MXF", ..Default::default() };
    let mut at = start as u64;
    // The timecode track runs as long as the file does.
    let mut clock = None;
    for item in 0..MAX_ITEMS {
        let Some((key, body, size)) = item_at(src, at)? else { break };
        if header_is_over(&key, item) {
            break;
        }
        let end = body.saturating_add(size);
        at = end;
        if key[4] != 0x02 || key[5] != 0x53 || key[8..14] != SET {
            continue;
        }
        match key[14] {
            0x27 | 0x28 | 0x29 | 0x51 if found.picture.is_none() => {
                let (picture, seconds) = picture(src, body, end)?;
                found.picture = Some(picture);
                found.seconds = seconds.or(found.seconds);
            }
            0x42 | 0x47 | 0x48 if found.sounds.len() < MAX_TRACKS => {
                let (sound, seconds) = sound(src, body, end)?;
                found.sounds.push(sound);
                found.seconds = found.seconds.or(seconds);
            }
            // The first one is the timecode of the programme itself.
            0x14 if clock.is_none() => clock = timecode(src, body, end)?,
            _ => {}
        }
    }
    if let Some((words, frames, base)) = clock {
        found.timecode = words;
        let rate = found.picture.as_ref().and_then(|p| p.rate).unwrap_or(base);
        found.seconds = found.seconds.or(frames.map(|frames| frames as f64 / rate));
    }
    Ok(Some(found))
}

fn number(src: &mut Source, body: u64, end: u64, tag: u16) -> io::Result<Option<u32>> {
    Ok(property::<4>(src, body, end, tag)?.map(u32::from_be_bytes))
}

fn byte(src: &mut Source, body: u64, end: u64, tag: u16) -> io::Result<Option<u8>> {
    Ok(property::<1>(src, body, end, tag)?.map(|[b]| b))
}

/// Two whole numbers, one over the other.
fn ratio(src: &mut Source, body: u64, end: u64, tag: u16) -> io::Result<Option<f64>> {
    Ok(property::<8>(src, body, end, tag)?.and_then(|[a, b, c, d, e, f, g, h]| {
        let (over, under) = (i32::from_be_bytes([a, b, c, d]), i32::from_be_bytes([e, f, g, h]));
        (over > 0 && under > 0).then(|| f64::from(over) / f64::from(under))
    }))
}

/// A length in edit units. A file still being written has -1 or 0 there.
fn units(src: &mut Source, body: u64, end: u64, tag: u16) -> io::Result<Option<i64>> {
    Ok(property::<8>(src, body, end, tag)?.map(i64::from_be_bytes).filter(|&n| n > 0))
}

fn picture(src: &mut Source, body: u64, end: u64) -> io::Result<(Picture, Option<f64>)> {
    let rate = ratio(src, body, end, 0x3001)?;
    let frames = units(src, body, end, 0x3002)?;
    let mut size = [0; 2];
    // What is shown, or else what is stored, which may have hidden lines.
    for (side, [shown, stored]) in size.iter_mut().zip([[0x3209, 0x3203], [0x3208, 0x3202]]) {
        let shown = number(src, body, end, shown)?.filter(|&n| n > 0);
        *side = match shown {
            Some(n) => n,
            None => number(src, body, end, stored)?.unwrap_or(0),
        };
    }
    let layout = byte(src, body, end, 0x320C)?;
    // Here a frame is kept as two fields, and the height is that of one.
    if layout == Some(1) {
        size[1] = size[1].saturating_mul(2);
    }
    let across = number(src, body, end, 0x3302)?;
    let down = number(src, body, end, 0x3308)?;
    let mut picture = Picture {
        codec: picture_name(src, body, end)?,
        size: Some((size[0], size[1])),
        rate: rate.map(usual),
        interlaced: match layout {
            Some(0) => Some(false),
            Some(1 | 3) => Some(true),
            _ => None,
        },
        bits: number(src, body, end, 0x3301)?.and_then(|bits| bits.try_into().ok()),
        chroma: match (across, down) {
            (Some(1), Some(1)) => Some("4:4:4"),
            (Some(2), Some(1)) => Some("4:2:2"),
            (Some(2), Some(2)) => Some("4:2:0"),
            (Some(4), Some(1)) => Some("4:1:1"),
            _ => None,
        },
        ..Default::default()
    };
    // Registered labels, of which the last bytes say which one it is.
    let transfer = property::<16>(src, body, end, 0x3210)?;
    picture.colour.transfer = match transfer.map(|label| (label[8..13].to_vec(), label[13])) {
        Some((group, which)) if group == [0x04, 0x01, 0x01, 0x01, 0x01] => match which {
            0x01 | 0x02 | 0x09 => 1,
            0x06 => 8,
            0x0A => 16,
            0x0B => 18,
            _ => 0,
        },
        _ => 0,
    };
    let primaries = property::<16>(src, body, end, 0x3219)?;
    picture.colour.primaries = match primaries.map(|label| (label[8..13].to_vec(), label[13])) {
        Some((group, which)) if group == [0x04, 0x01, 0x01, 0x01, 0x03] => match which {
            0x01 => 6,
            0x02 => 5,
            0x03 => 1,
            0x04 => 9,
            0x06 => 12,
            _ => 0,
        },
        _ => 0,
    };
    Ok((picture, frames.zip(rate).map(|(frames, rate)| frames as f64 / rate)))
}

fn sound(src: &mut Source, body: u64, end: u64) -> io::Result<(Sound, Option<f64>)> {
    let sound = Sound {
        codec: "Audio: PCM".into(),
        channels: number(src, body, end, 0x3D07)?,
        hertz: ratio(src, body, end, 0x3D03)?.map(|h| h as u32),
        bits: number(src, body, end, 0x3D01)?,
        language: None,
    };
    let (rate, length) = (ratio(src, body, end, 0x3001)?, units(src, body, end, 0x3002)?);
    Ok((sound, length.zip(rate).map(|(length, rate)| length as f64 / rate)))
}

type Clock = (Option<String>, Option<i64>, f64);

/// Where the timecode starts, its length in frames, and its frames per second.
fn timecode(src: &mut Source, body: u64, end: u64) -> io::Result<Option<Clock>> {
    let Some(start) = property::<8>(src, body, end, 0x1501)?.map(i64::from_be_bytes) else {
        return Ok(None);
    };
    let Some(base) = property::<2>(src, body, end, 0x1502)?.map(u16::from_be_bytes) else {
        return Ok(None);
    };
    let drop = byte(src, body, end, 0x1503)? == Some(1);
    let start = start.try_into().ok();
    let words = start.and_then(|start| super::details::timecode(start, base.into(), drop));
    let frames = units(src, body, end, 0x0202)?;
    Ok((base > 0).then_some((words, frames, base.into())))
}
