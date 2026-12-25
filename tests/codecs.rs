//! Codec names read from real files. The samples are generated test patterns
//! (see scripts/make-samples.sh).

use drabscan::media::{FileKind, details::details, kind_from_name, probe, source::Source};
use std::fs::File;
use std::path::PathBuf;

fn sample(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn codec(name: &str) -> Option<String> {
    let file = File::open(sample(name)).unwrap();
    probe(&mut Source::from_file(file).unwrap()).unwrap()
}

macro_rules! names_codec {
    ($($test:ident: $file:literal => $codec:literal;)*) => {
        $(#[test] fn $test() { assert_eq!(codec($file).as_deref(), Some($codec)); })*
        const EVERY_SAMPLE: &[&str] = &[$($file),*];
    };
}

names_codec! {
    prores_hq_mov: "prores_hq.mov" => "ProRes 422 HQ";
    prores_proxy_mov: "prores_proxy.mov" => "ProRes 422 Proxy";
    prores_4444_mov: "prores_4444.mov" => "ProRes 4444";
    prores_hq_mxf: "prores_hq.mxf" => "ProRes 422 HQ";
    dnxhr_hq_mov: "dnxhr_hq.mov" => "DNxHR HQ";
    dnxhr_lb_mxf: "dnxhr_lb.mxf" => "DNxHR LB";
    dnxhd_mov: "dnxhd.mov" => "DNxHD";
    h264_mp4: "h264.mp4" => "H.264";
    h264_index_first: "h264_faststart.mov" => "H.264";
    h264_mkv: "h264.mkv" => "H.264";
    h264_ts: "h264.ts" => "H.264";
    h264_m2ts: "h264.m2ts" => "H.264";
    hevc_mp4: "hevc.mp4" => "HEVC (H.265)";
    hevc_mkv: "hevc.mkv" => "HEVC (H.265)";
    mpeg2_mxf: "mpeg2.mxf" => "MPEG-2";
    mpeg2_mpg: "mpeg2.mpg" => "MPEG-2";
    dv_avi: "dv.avi" => "DV";
    ffv1_mkv: "ffv1.mkv" => "FFV1";
    vp9_webm: "vp9.webm" => "VP9";
    wmv2_wmv: "wmv2.wmv" => "Windows Media Video";
    cineform_mov: "cineform.mov" => "CineForm";
    video_wins_over_sound: "mpeg4_with_sound.mov" => "MPEG-4 Visual";
    wav: "tone.wav" => "Audio: PCM";
    aiff: "tone.aiff" => "Audio: PCM";
    m4a: "tone.m4a" => "Audio: AAC";
    flac: "tone.flac" => "Audio: FLAC";
    mp3: "tone.mp3" => "Audio: MP3";
    sound_only_mxf: "tone.mxf" => "Audio: PCM";
    opus: "tone.ogg" => "Audio: Opus";
    flv: "h264.flv" => "H.264";
    h264_vob: "h264.vob" => "H.264";
    raw_dv: "dv.dv" => "DV";
    w64: "tone.w64" => "Audio: PCM";
    aac: "tone.aac" => "Audio: AAC";
    mp2: "tone.mp2" => "Audio: MPEG";
    camera_mov: "camera.mov" => "ProRes 422 HQ";
    camera_mxf: "camera.mxf" => "ProRes 422 HQ";
    hdr_mp4: "hdr.mp4" => "HEVC (H.265)";
    hlg_mkv: "hlg.mkv" => "HEVC (H.265)";
    fields_ts: "fields.ts" => "H.264";
    turned_mp4: "turned.mp4" => "H.264";
}

#[test]
fn a_file_that_only_looks_like_a_movie_has_no_codec() {
    assert_eq!(codec("fake.mov"), None);
}

#[test]
fn an_empty_file_has_no_codec() {
    assert_eq!(probe(&mut Source::from_bytes(&[])).unwrap(), None);
}

#[test]
fn text_and_filler_are_not_mistaken_for_sound() {
    let utf16: Vec<u8> =
        "export const a = 1;\n".repeat(50).encode_utf16().flat_map(u16::to_le_bytes).collect();
    let utf16 = [&[0xFF, 0xFE], &utf16[..]].concat();
    for bytes in [utf16, vec![0xFF; 5000], [&[0xFF, 0xFB, 0x90, 0x00][..], &[0; 5000]].concat()] {
        assert_eq!(probe(&mut Source::from_bytes(&bytes)).unwrap(), None);
    }
}

/// An element whose header crosses the end of the element around it.
#[test]
fn a_matroska_header_past_its_parent_is_harmless() {
    let mut bytes = vec![0x1A, 0x45, 0xDF, 0xA3, 0x80, 0x18, 0x53, 0x80, 0x67, 0x89];
    bytes.extend([0x16, 0x54, 0xAE, 0x6B, 0x84]); // Tracks, 4 bytes long
    bytes.extend([0xAE, 0x82, 0x83, 0x40, 0x01, 0x01, 0x01, 0x01]); // TrackType with a long size
    let _ = probe(&mut Source::from_bytes(&bytes));
}

/// Cameras write the index at the end, after the picture data.
#[test]
fn a_huge_movie_is_not_read_through() {
    let original = std::fs::read(sample("h264.mp4")).unwrap();
    let mdat = find(&original, b"mdat") - 4;
    let moov = find(&original, b"moov") - 4;
    assert!(mdat < moov, "the sample keeps its index at the end");

    // The same movie with a 3 GB hole where the picture data goes.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.mp4");
    let gap: u64 = 3_000_000_000;
    let mut start = original[..mdat].to_vec();
    start.extend_from_slice(&1u32.to_be_bytes());
    start.extend_from_slice(b"mdat");
    start.extend_from_slice(&(16 + gap).to_be_bytes());
    use std::io::{Seek, SeekFrom, Write};
    let mut file = File::create(&path).unwrap();
    make_sparse(&path);
    file.write_all(&start).unwrap();
    file.seek(SeekFrom::Current(gap as i64)).unwrap();
    file.write_all(&original[moov..]).unwrap();
    drop(file);

    let mut src = Source::from_file(File::open(&path).unwrap()).unwrap();
    assert_eq!(probe(&mut src).unwrap().as_deref(), Some("H.264"));
    assert!(src.bytes_read() < 1_000_000, "read {} bytes", src.bytes_read());
}

#[cfg(windows)]
fn make_sparse(path: &std::path::Path) {
    let _ = std::process::Command::new("fsutil").args(["sparse", "setflag"]).arg(path).output();
}
#[cfg(not(windows))]
fn make_sparse(_: &std::path::Path) {}

fn find(haystack: &[u8], needle: &[u8]) -> usize {
    haystack.windows(needle.len()).position(|w| w == needle).unwrap()
}

/// Damaged files are normal on a big share. None may crash or hang a scan.
#[test]
fn damaged_files_never_crash() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for name in EVERY_SAMPLE {
        let original = std::fs::read(sample(name)).unwrap();
        let headers = original.len().min(8192);
        for round in 0..400 {
            let mut bytes = original.clone();
            for _ in 0..1 + random() % 8 {
                // Half the damage lands in the last part, where movie indexes often are.
                let at = if random() % 2 == 0 {
                    random() as usize % headers
                } else {
                    bytes.len() - 1 - random() as usize % headers
                };
                bytes[at] = if random() % 3 == 0 { 0xFF } else { random() as u8 };
            }
            if round % 4 == 0 {
                bytes.truncate(random() as usize % original.len());
            }
            let _ = probe(&mut Source::from_bytes(&bytes));
            if let Ok(Some(found)) = details(&mut Source::from_bytes(&bytes)) {
                let _ = (found.lines(), found.json());
            }
        }
    }
}

#[test]
fn only_media_files_are_opened() {
    assert!(matches!(kind_from_name(b"Interview.MOV"), FileKind::NeedsProbe));
    assert!(matches!(kind_from_name(b"take.01.mxf"), FileKind::NeedsProbe));
    assert!(matches!(kind_from_name(b"budget.xlsx"), FileKind::NotMedia));
    assert!(matches!(kind_from_name(b"mov"), FileKind::NotMedia));
    assert!(matches!(kind_from_name(b".mov"), FileKind::NotMedia));
}

#[test]
fn frame_sequences_are_named_without_opening_each_frame() {
    assert!(matches!(kind_from_name(b"shot_0001.dpx"), FileKind::ByName("Frames: DPX")));
    assert!(matches!(kind_from_name(b"shot_0001.EXR"), FileKind::ByName("Frames: OpenEXR")));
}
