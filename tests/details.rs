//! What files say about themselves, read from real ones. The samples are
//! generated test patterns (see scripts/make-samples.sh), and FFmpeg's own
//! ffprobe agrees on them.

use drabscan::media::details::{Details, details, of_file};
use drabscan::media::source::Source;
use std::path::PathBuf;

fn sample(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn read(name: &str) -> Details {
    of_file(&sample(name)).unwrap().unwrap_or_else(|| panic!("nothing about {name}"))
}

/// The line called `line`, or nothing.
fn says(name: &str, line: &str) -> String {
    let lines = read(name).lines();
    lines.into_iter().find(|l| l.0 == line).map_or(String::new(), |l| l.1)
}

#[test]
fn a_camera_file_says_the_same_in_mov_and_mxf() {
    for name in ["camera.mov", "camera.mxf"] {
        assert_eq!(says(name, "Codec"), "ProRes 422 HQ", "{name}");
        assert_eq!(says(name, "Picture"), "64 × 64, 29.97 fps, progressive", "{name}");
        assert_eq!(says(name, "Colour"), "10-bit 4:2:2", "{name}");
        assert_eq!(says(name, "Timecode"), "10:00:00;00", "{name}");
    }
    assert_eq!(says("camera.mov", "Sound"), "PCM, stereo, 48 kHz, 24-bit");
    assert_eq!(says("camera.mxf", "Sound"), "2 tracks of PCM, mono, 48 kHz, 24-bit");
}

#[test]
fn hdr_is_named_in_each_container() {
    assert_eq!(says("hdr.mp4", "Colour"), "10-bit 4:2:0, BT.2020, PQ (HDR)");
    assert_eq!(says("hlg.mkv", "Colour"), "10-bit 4:2:0, BT.2020, HLG (HDR)");
    assert!(read("hdr.mp4").picture.unwrap().colour.hdr());
    assert!(!read("h264.mp4").picture.unwrap().colour.hdr());
}

/// Transport streams say nothing about the picture, so the codec has to. The
/// 1080 lines are 1088 with 8 cut off, which counts double in fields.
#[test]
fn a_stream_is_measured_by_its_codec_and_its_clock() {
    let found = read("fields.ts");
    let picture = found.picture.unwrap();
    assert_eq!(picture.size, Some((1920, 1080)));
    assert_eq!(picture.rate, Some(25.0));
    // It may hold fields or whole frames, and does not say which up front.
    assert_eq!(picture.interlaced, None);
    let seconds = found.seconds.unwrap();
    assert!((1.0..1.3).contains(&seconds), "{seconds}");
}

#[test]
fn older_formats_have_a_size_and_a_rate_too() {
    for name in ["mpeg2.mpg", "mpeg2.mxf", "dv.avi", "dv.dv"] {
        assert!(says(name, "Picture").starts_with("720 × 576, 25 fps"), "{name}");
    }
    for name in ["h264.mkv", "h264.ts", "h264.m2ts", "h264.vob", "h264.mp4", "vp9.webm"] {
        assert_eq!(says(name, "Picture"), "64 × 64, 25 fps, progressive", "{name}");
    }
    assert_eq!(says("mpeg2.mpg", "Codec"), "MPEG-2, Main at Main level");
    assert_eq!(says("h264.mp4", "Codec"), "H.264, High, level 1.0");
}

#[test]
fn a_phone_video_filmed_upright_is_turned() {
    assert_eq!(read("turned.mp4").picture.unwrap().turned, 90);
    assert_eq!(read("h264.mp4").picture.unwrap().turned, 0);
}

#[test]
fn formats_without_more_to_say_still_have_a_codec() {
    assert_eq!(says("wmv2.wmv", "Codec"), "Windows Media Video");
    assert_eq!(says("tone.mp3", "Sound"), "MP3");
    assert_eq!(says("tone.wav", "Sound"), "PCM, mono, 44.1 kHz, 24-bit");
    assert_eq!(of_file(&sample("fake.mov")).unwrap(), None);
    assert!(of_file(&sample("")).is_err(), "a folder");
}

/// The codec here is the one a scan shows, or a file would seem to have two.
#[test]
fn details_and_scans_name_the_same_codec() {
    for entry in std::fs::read_dir(sample("")).unwrap() {
        let path = entry.unwrap().path();
        let open = || Source::from_file(std::fs::File::open(&path).unwrap()).unwrap();
        let scanned = drabscan::media::probe(&mut open()).unwrap();
        let found = details(&mut open()).unwrap();
        let named = found
            .and_then(|d| d.picture.map(|p| p.codec).or(d.sounds.first().map(|s| s.codec.clone())));
        assert_eq!(named, scanned, "{}", path.display());
    }
}

/// No number in a file may be taken at its word. This sets each four bytes of
/// the headers to the values that most often go wrong.
#[test]
fn hostile_numbers_are_harmless() {
    let names =
        ["camera.mov", "camera.mxf", "hdr.mp4", "hlg.mkv", "h264.ts", "dv.avi", "mpeg2.mpg"];
    let values = [[0xFF; 4], [0; 4], [0x7F, 0xFF, 0xFF, 0xFF], [0x80, 0, 0, 0], [0, 0, 0, 1]];
    std::thread::scope(|scope| {
        for name in names {
            scope.spawn(move || {
                let original = std::fs::read(sample(name)).unwrap();
                let places =
                    (0..original.len() - 4).filter(|at| *at < 3000 || *at + 3000 > original.len());
                for at in places {
                    // One value a place, and another at the next, keeps this short.
                    let mut bytes = original.clone();
                    bytes[at..at + 4].copy_from_slice(&values[at % values.len()]);
                    if let Ok(Some(found)) = details(&mut Source::from_bytes(&bytes)) {
                        let _ = (found.lines(), found.json());
                    }
                }
            });
        }
    });
}

/// A box may give its size in eight more bytes, and those can lie past the end of
/// the box around it.
#[test]
fn a_long_box_header_past_its_parent_is_harmless() {
    let long = |kind: &[u8; 4]| [&[0, 0, 0, 1], &kind[..], &[0, 0, 0, 0, 0, 0, 0, 16]].concat();
    let boxed = |kind: &[u8; 4], body: &[u8]| {
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
    };
    // Each time only the first eight bytes of the inner box fit.
    for (inner, before) in [(b"avc1", 8), (b"avcC", 8 + 8 + 78), (b"stts", 0)] {
        let cut = &long(inner)[..8];
        let entry = |more: &[u8]| boxed(b"avc1", &[&[0; 78], more].concat());
        let stsd = match before {
            8 => boxed(b"stsd", &[&[0; 8], cut].concat()),
            0 => boxed(b"stsd", &[&[0; 8][..], &entry(&[])].concat()),
            _ => boxed(b"stsd", &[&[0; 8][..], &entry(cut)].concat()),
        };
        let table = if before == 0 { [&stsd, cut].concat() } else { stsd };
        let hdlr = boxed(b"hdlr", &[&[0; 8][..], b"vide", &[0; 12]].concat());
        let mdhd = boxed(b"mdhd", &[0; 24]);
        let minf = boxed(b"minf", &boxed(b"stbl", &table));
        let trak = boxed(b"trak", &boxed(b"mdia", &[hdlr, mdhd, minf].concat()));
        let mut movie = [boxed(b"ftyp", b"qt  "), boxed(b"moov", &trak)].concat();
        movie.extend([0, 0, 0, 0, 0, 0, 0, 16].repeat(8));
        let _ = details(&mut Source::from_bytes(&movie));
        let _ = drabscan::media::probe(&mut Source::from_bytes(&movie));
    }
}

/// A list of boxes that hold nothing, as many as fit, is the slowest file to read.
#[test]
fn a_file_made_to_be_slow_is_given_up_on() {
    let mut bytes = b"\0\0\0\x08free".repeat(100_000);
    let inner = bytes.len() as u32;
    let mut trak = (inner + 8).to_be_bytes().to_vec();
    trak.extend(b"trak");
    trak.append(&mut bytes);
    let mut movie = b"\0\0\0\x08ftyp\0\0\0\0moov".to_vec();
    for _ in 0..30 {
        movie.extend(&trak);
    }
    let mut src = Source::from_bytes(&movie);
    let start = std::time::Instant::now();
    let _ = details(&mut src);
    assert!(src.bytes_read() <= 17 * 1024 * 1024);
    assert!(start.elapsed().as_secs() < 20, "took {:?}", start.elapsed());
}
