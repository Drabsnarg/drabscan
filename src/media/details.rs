//! What a media file says about itself: picture size, frame rate, duration,
//! colour, timecode and sound. Read for one file at a time, when somebody asks
//! about it; a scan only wants the codec.
//!
//! Like the codec, all of it comes from the headers. Whatever a file does not
//! say, or says in a way that cannot be right, is left out and never guessed.

use super::{asf, audio, bits, isobmff, matroska, mpeg, mxf, riff, source::Source};
use crate::json::Json;
use std::fs::{self, File};
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Details {
    /// The kind of file, where drabscan has more to say than its codec.
    pub container: &'static str,
    pub seconds: Option<f64>,
    /// Where the file's own timecode starts.
    pub timecode: Option<String>,
    pub picture: Option<Picture>,
    pub sounds: Vec<Sound>,
    /// The length of the file.
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Picture {
    pub codec: String,
    pub profile: Option<String>,
    /// Width and height as stored, before any turning.
    pub size: Option<(u32, u32)>,
    /// Degrees to turn the picture clockwise to see it upright.
    pub turned: u16,
    /// Frames per second.
    pub rate: Option<f64>,
    /// The time between frames changes, so `rate` is an average.
    pub rate_varies: bool,
    pub interlaced: Option<bool>,
    pub bits: Option<u8>,
    pub chroma: Option<&'static str>,
    pub colour: Colour,
}

/// The numbers of ITU-T H.273, which every container uses. 0 is "not said".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Colour {
    pub primaries: u16,
    pub transfer: u16,
    pub dolby_vision: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sound {
    pub codec: String,
    pub channels: Option<u32>,
    pub hertz: Option<u32>,
    pub bits: Option<u32>,
    pub language: Option<String>,
}

/// The details of the file at `path`. One that is kept online only is not
/// opened, since that would download it.
pub fn of_file(path: &Path) -> io::Result<Option<Details>> {
    let about = fs::metadata(path)?;
    if about.is_dir() {
        return Err(io::Error::other("this is a folder"));
    }
    // Opening a pipe would wait for somebody to write to it.
    if !about.is_file() {
        return Err(io::Error::other("this is not a file"));
    }
    if crate::scan::is_in_cloud(&about) {
        return Err(io::Error::other("stored online only, so not opened"));
    }
    details(&mut Source::from_file(File::open(path)?)?)
}

/// Everything the headers of a file say. `None` when it is not a media format
/// drabscan knows.
pub fn details(src: &mut Source) -> io::Result<Option<Details>> {
    let head = src.read_up_to(0, 16)?.to_vec();
    if head.len() < 8 {
        return Ok(None);
    }
    let found = if isobmff::looks_like(&head) {
        isobmff::details(src)?
    } else if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        matroska::details(src)?
    } else if head.starts_with(b"RIFF") || head.starts_with(b"RF64") || head.starts_with(b"BW64") {
        riff::details(src)?
    } else if head.starts_with(&asf::HEADER) || audio::probe(src, &head)?.is_some() {
        None
    } else if let Some(found) = mxf::details(src)? {
        Some(found)
    } else {
        mpeg::details(src)?
    };
    // Other formats, and files too damaged for more, still have a codec.
    let mut found = match found {
        Some(found) if found.picture.is_some() || !found.sounds.is_empty() => found,
        _ => match super::probe(src)? {
            Some(codec) => only(codec),
            None => return Ok(None),
        },
    };
    found.bytes = src.len();
    found.tidy();
    Ok(Some(found))
}

fn only(codec: String) -> Details {
    let mut found = Details::default();
    match codec.strip_prefix("Audio: ") {
        Some(_) => found.sounds.push(Sound { codec, ..Default::default() }),
        None => found.picture = Some(Picture { codec, ..Default::default() }),
    }
    found
}

impl Details {
    /// Drops what cannot be right and adds what the codec alone settles.
    fn tidy(&mut self) {
        // Nobody has a year of film in one file.
        self.seconds = self.seconds.filter(|s| s.is_finite() && *s > 0.0 && *s < 3.2e7);
        if let Some(picture) = &mut self.picture {
            picture.size = picture.size.filter(|&(w, h)| w > 0 && h > 0 && w < 65536 && h < 65536);
            picture.rate = picture.rate.filter(|r| r.is_finite() && *r > 0.01 && *r < 10_000.0);
            picture.bits = picture.bits.filter(|b| (1..=32).contains(b));
            let settled = match &*picture.codec {
                "ProRes 4444" | "ProRes 4444 XQ" => Some((12, "4:4:4")),
                name if name.starts_with("ProRes 422") => Some((10, "4:2:2")),
                "DNxHR LB" | "DNxHR SQ" | "DNxHR HQ" => Some((8, "4:2:2")),
                _ => None,
            };
            if let Some((bits, chroma)) = settled {
                (picture.bits, picture.chroma) = (Some(bits), Some(chroma));
            }
        }
        for sound in &mut self.sounds {
            sound.channels = sound.channels.filter(|c| (1..=1024).contains(c));
            sound.hertz = sound.hertz.filter(|h| (1000..=6_144_000).contains(h));
            // Only plain sound has a fixed depth. Elsewhere the field is filler.
            let plain = matches!(
                &*sound.codec,
                "Audio: PCM" | "Audio: FLAC" | "Audio: Apple Lossless" | "Audio: Dolby TrueHD"
            );
            sound.bits = sound.bits.filter(|b| plain && (1..=64).contains(b));
        }
    }

    /// Bits per second, over the whole file.
    pub fn data_rate(&self) -> Option<f64> {
        // Under a second, the headers would count for more than the content.
        self.seconds.filter(|s| *s >= 1.0).map(|s| self.bytes as f64 * 8.0 / s)
    }

    /// A name and a value for each thing that is known, ready to be shown.
    pub fn lines(&self) -> Vec<(&'static str, String)> {
        let mut lines = Vec::new();
        let mut add = |name, parts: Vec<String>| {
            if !parts.is_empty() {
                lines.push((name, parts.join(", ")));
            }
        };
        if let Some(picture) = &self.picture {
            add(
                "Codec",
                [Some(picture.codec.clone()), picture.profile.clone()]
                    .into_iter()
                    .flatten()
                    .collect(),
            );
            let mut frame = Vec::new();
            frame.extend(picture.size.map(|(w, h)| format!("{w} × {h}")));
            if picture.turned != 0 {
                frame.push(format!("turned {}°", picture.turned));
            }
            frame.extend(picture.rate.map(|rate| {
                let about = if picture.rate_varies { " on average" } else { "" };
                format!("{} fps{about}", short(rate))
            }));
            frame.extend(
                picture.interlaced.map(|i| if i { "interlaced" } else { "progressive" }.into()),
            );
            add("Picture", frame);
            let mut colour = Vec::new();
            let depth = picture.bits.map(|bits| format!("{bits}-bit"));
            let sampling = [depth, picture.chroma.map(Into::into)];
            let sampling: Vec<String> = sampling.into_iter().flatten().collect();
            if !sampling.is_empty() {
                colour.push(sampling.join(" "));
            }
            colour.extend(picture.colour.words().into_iter().map(String::from));
            add("Colour", colour);
        }
        let times = [self.seconds.map(clock)];
        add("Duration", times.into_iter().flatten().collect());
        add("Timecode", self.timecode.iter().cloned().collect());
        let speed = self.data_rate().map(|rate| {
            let mega = rate / 1e6;
            if mega >= 10.0 { format!("{mega:.0} Mbit/s") } else { format!("{mega:.1} Mbit/s") }
        });
        add("Data rate", speed.into_iter().collect());
        // Broadcast files hold many tracks of the same kind.
        for run in self.sounds.chunk_by(|a, b| a == b) {
            let words = run[0].words();
            let words =
                if run.len() > 1 { format!("{} tracks of {words}", run.len()) } else { words };
            add("Sound", vec![words]);
        }
        add(
            "Format",
            (!self.container.is_empty()).then(|| self.container.into()).into_iter().collect(),
        );
        lines
    }

    pub fn json(&self) -> Vec<(&'static str, Json)> {
        let thousandths = |n: f64| Json::Thousandths((n * 1000.0).round() as i64);
        let some = |text: &str| Some(text).filter(|t| !t.is_empty()).into();
        let picture = self.picture.as_ref().map(|p| {
            Json::Object(vec![
                ("codec", (&*p.codec).into()),
                ("profile", p.profile.as_deref().into()),
                ("width", p.size.map(|s| s.0).into()),
                ("height", p.size.map(|s| s.1).into()),
                ("turned", u32::from(p.turned).into()),
                ("frames_per_second", p.rate.map(thousandths).into()),
                ("frame_rate_varies", p.rate_varies.into()),
                ("interlaced", p.interlaced.into()),
                ("bits", p.bits.map(u32::from).into()),
                ("chroma", p.chroma.into()),
                ("primaries", p.colour.primaries().into()),
                ("transfer", p.colour.transfer().into()),
                ("hdr", p.colour.hdr().into()),
                ("dolby_vision", p.colour.dolby_vision.into()),
            ])
        });
        let sound = |s: &Sound| {
            Json::Object(vec![
                ("codec", s.name().into()),
                ("channels", s.channels.into()),
                ("hertz", s.hertz.into()),
                ("bits", s.bits.into()),
                ("language", s.language.as_deref().into()),
            ])
        };
        vec![
            ("container", some(self.container)),
            ("bytes", self.bytes.into()),
            ("seconds", self.seconds.map(thousandths).into()),
            ("timecode", self.timecode.as_deref().into()),
            ("picture", picture.into()),
            ("sounds", self.sounds.iter().map(sound).collect()),
        ]
    }
}

impl Colour {
    pub fn primaries(self) -> Option<&'static str> {
        Some(match self.primaries {
            1 => "BT.709",
            5 => "BT.601 (PAL)",
            6 | 7 => "BT.601 (NTSC)",
            9 => "BT.2020",
            11 => "DCI-P3",
            12 => "Display P3",
            _ => return None,
        })
    }

    pub fn transfer(self) -> Option<&'static str> {
        Some(match self.transfer {
            // The three standards share one curve.
            1 | 6 | 14 | 15 => "SDR",
            8 => "linear",
            13 => "sRGB",
            16 => "PQ",
            18 => "HLG",
            _ => return None,
        })
    }

    pub fn hdr(self) -> bool {
        self.dolby_vision || matches!(self.transfer, 16 | 18)
    }

    fn words(self) -> Vec<&'static str> {
        let transfer = match self.transfer {
            16 => Some("PQ (HDR)"),
            18 => Some("HLG (HDR)"),
            _ => self.transfer(),
        };
        let vision = self.dolby_vision.then_some("Dolby Vision");
        [self.primaries(), transfer, vision].into_iter().flatten().collect()
    }
}

impl Sound {
    /// A list of codecs has pictures and sound in it. Here it is plain which this is.
    fn name(&self) -> &str {
        self.codec.strip_prefix("Audio: ").unwrap_or(&self.codec)
    }

    fn words(&self) -> String {
        let mut words = vec![self.name().to_string()];
        words.extend(self.channels.map(|channels| match channels {
            1 => "mono".into(),
            2 => "stereo".into(),
            n => format!("{n} channels"),
        }));
        words.extend(self.hertz.map(|hertz| format!("{} kHz", short(hertz as f64 / 1000.0))));
        words.extend(self.bits.map(|bits| format!("{bits}-bit")));
        words.extend(self.language.clone());
        words.join(", ")
    }
}

/// Up to three decimals, without zeros at the end: 25, 29.97, 23.976.
fn short(number: f64) -> String {
    let text = format!("{number:.3}");
    text.trim_end_matches('0').trim_end_matches('.').into()
}

/// `1:02:03`, or `2:03`, or `0.4 seconds`.
fn clock(seconds: f64) -> String {
    if seconds < 1.0 {
        return format!("{} seconds", short(seconds));
    }
    let whole = seconds.round() as u64;
    let (h, m, s) = (whole / 3600, whole / 60 % 60, whole % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// The nearest usual frame rate, for files that store a rounded frame time.
pub(super) fn usual(rate: f64) -> f64 {
    let whole = rate.round();
    [whole, whole * 1000.0 / 1001.0]
        .into_iter()
        .find(|usual| (rate - usual).abs() < usual * 1e-5)
        .unwrap_or(rate)
}

/// Frames counted from midnight, as `10:00:00:00`. Drop-frame has `;` before the frames.
pub(super) fn timecode(frame: u64, base: u64, drop: bool) -> Option<String> {
    if !(1..=240).contains(&base) {
        return None;
    }
    let drop = drop && base.is_multiple_of(30);
    let mut frame = frame;
    if drop {
        // Two numbers in 30 are skipped each minute, except every tenth.
        let skipped = base / 15;
        let ten = base * 600 - skipped * 9;
        let minute = base * 60 - skipped;
        let (tens, rest) = (frame / ten, frame % ten);
        let minutes = if rest < base * 60 { 0 } else { 1 + (rest - base * 60) / minute };
        frame = frame.checked_add(skipped.checked_mul(tens.checked_mul(9)? + minutes)?)?;
    }
    let seconds = frame / base;
    let mark = if drop { ';' } else { ':' };
    let (h, m, s) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    Some(format!("{h:02}:{m:02}:{s:02}{mark}{:02}", frame % base))
}

impl Picture {
    /// Fills in what the codec's own setup data says.
    pub(super) fn learn(&mut self, setup: bits::Setup) {
        self.profile = setup.profile.or(self.profile.take());
        self.size = self.size.or(setup.size);
        self.rate = self.rate.or(setup.rate);
        self.interlaced = self.interlaced.or(setup.progressive.then_some(false));
        self.bits = setup.bits.or(self.bits);
        self.chroma = setup.chroma.or(self.chroma);
        if self.colour.primaries == 0 {
            self.colour.primaries = setup.primaries;
        }
        if self.colour.transfer == 0 {
            self.colour.transfer = setup.transfer;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecode_counts_like_a_deck() {
        let at = |frame, base, drop| timecode(frame, base, drop).unwrap();
        assert_eq!(at(0, 25, false), "00:00:00:00");
        assert_eq!(at(90_000 * 10, 25, false), "10:00:00:00");
        assert_eq!(at(1799, 30, true), "00:00:59;29");
        assert_eq!(at(1800, 30, true), "00:01:00;02");
        assert_eq!(at(17_982, 30, true), "00:10:00;00");
        assert_eq!(at(107_892, 30, true), "01:00:00;00");
        assert_eq!(at(3600, 60, true), "00:01:00;04");
        assert_eq!(at(90_000 * 25, 25, false), "01:00:00:00");
        // Drop-frame exists only for the NTSC rates.
        assert_eq!(at(25, 25, true), "00:00:01:00");
        assert_eq!(timecode(5, 0, false), None);
        let _ = timecode(u64::MAX, 30, true);
    }

    #[test]
    fn rounded_frame_times_give_the_usual_rate() {
        assert_eq!(short(usual(1e9 / 41_708_333.0)), "23.976");
        assert_eq!(short(usual(1e9 / 33_366_666.0)), "29.97");
        assert_eq!(usual(1e9 / 40_000_000.0), 25.0);
        assert_eq!(short(usual(14.7)), "14.7");
    }

    #[test]
    fn durations_read_like_a_clock() {
        assert_eq!(clock(0.04), "0.04 seconds");
        assert_eq!(clock(62.4), "1:02");
        assert_eq!(clock(3723.0), "1:02:03");
    }
}
