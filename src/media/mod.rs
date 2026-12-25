//! Works out the codec of a media file from a few kilobytes of its headers.
//!
//! The parsers follow the published container layouts. They only look for the
//! codec, treat every length in the file as untrusted, and return `None` when
//! something does not add up.

mod asf;
mod audio;
mod bits;
pub mod details;
mod flv;
mod fourcc;
mod isobmff;
mod matroska;
mod mpeg;
mod mxf;
mod riff;
pub mod source;

use source::Source;
use std::io;

/// What a file name alone says about a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    NotMedia,
    /// The name is enough. Used for frame sequences, where opening a million
    /// frames would tell us nothing new.
    ByName(&'static str),
    NeedsProbe,
}

const PROBED: &[&str] = &[
    "3g2", "3gp", "aac", "ac3", "aif", "aifc", "aiff", "asf", "avi", "braw", "bwf", "caf", "crm",
    "dif", "divx", "dv", "f4v", "flac", "flv", "insv", "lrv", "m2p", "m2t", "m2ts", "m2v", "m4a",
    "m4b", "m4v", "mk3d", "mka", "mkv", "mod", "mov", "mp2", "mp3", "mp4", "mpeg", "mpg", "mts",
    "mxf", "oga", "ogg", "ogv", "opus", "qt", "r3d", "rf64", "tod", "ts", "vob", "w64", "wav",
    "webm", "wma", "wmv",
];

pub fn kind_from_name(name: &[u8]) -> FileKind {
    let Some(dot) = name.iter().rposition(|&b| b == b'.').filter(|&at| at > 0) else {
        return FileKind::NotMedia;
    };
    let ext = name[dot + 1..].to_ascii_lowercase();
    match ext.as_slice() {
        b"dpx" => FileKind::ByName("Frames: DPX"),
        b"exr" => FileKind::ByName("Frames: OpenEXR"),
        b"ari" => FileKind::ByName("Frames: ARRIRAW"),
        ext if PROBED.iter().any(|known| known.as_bytes() == ext) => FileKind::NeedsProbe,
        _ => FileKind::NotMedia,
    }
}

/// The codec that decides how big the file is: the picture codec when there is
/// a picture, otherwise the sound codec. `None` when the file is not a media
/// format drabscan knows.
pub fn probe(src: &mut Source) -> io::Result<Option<String>> {
    let head = src.read_up_to(0, 16)?.to_vec();
    if head.len() < 8 {
        return Ok(None);
    }
    if isobmff::looks_like(&head) {
        return isobmff::probe(src);
    }
    if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return matroska::probe(src);
    }
    if head.starts_with(b"RIFF") || head.starts_with(b"RF64") || head.starts_with(b"BW64") {
        return riff::probe(src);
    }
    if head.starts_with(&asf::HEADER) {
        return asf::probe(src);
    }
    if &head[4..7] == b"RED" {
        return Ok(Some("REDCODE RAW".into()));
    }
    if head.starts_with(b"FLV\x01") {
        return flv::probe(src);
    }
    // Raw DV is a run of 80-byte blocks: a header, then subcode.
    if head.starts_with(&[0x1F, 0x07, 0x00])
        && src.array::<1>(80)?.is_some_and(|[kind]| kind & 0xE0 == 0x20)
    {
        return Ok(Some("DV".into()));
    }
    if let Some(found) = audio::probe(src, &head)? {
        return Ok(Some(found));
    }
    if let Some(found) = mxf::probe(src)? {
        return Ok(Some(found));
    }
    mpeg::probe(src)
}

/// Picks the label for a file from the tracks found in it.
#[derive(Default)]
struct Tracks {
    video: Option<String>,
    audio: Option<String>,
}

impl Tracks {
    fn label(self) -> Option<String> {
        self.video.or(self.audio)
    }
}

/// Names a codec we recognise as one but have no name for, so it still gets its own row.
fn unlisted(code: &[u8]) -> String {
    let code = String::from_utf8_lossy(code);
    let code = code.trim_matches(['\0', ' ']);
    if !code.is_empty() && code.chars().all(|c| c.is_ascii_graphic() || c == ' ') {
        format!("Unlisted codec \"{code}\"")
    } else {
        "Unlisted codec".into()
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}
