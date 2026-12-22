//! Names for the four-character codes used by MOV, MP4, AVI and WMV.

/// Avid's DNxHR compression ids.
fn dnxhr(cid: Option<u32>) -> &'static str {
    match cid {
        Some(1270) => "DNxHR 444",
        Some(1271) => "DNxHR HQX",
        Some(1272) => "DNxHR HQ",
        Some(1273) => "DNxHR SQ",
        Some(1274) => "DNxHR LB",
        _ => "DNxHR",
    }
}

/// `entry` is the track description that follows the code, when the container has one.
pub fn video(code: [u8; 4], entry: &[u8]) -> String {
    let name = match &code {
        b"apch" => "ProRes 422 HQ",
        b"apcn" => "ProRes 422",
        b"apcs" => "ProRes 422 LT",
        b"apco" => "ProRes 422 Proxy",
        b"ap4h" => "ProRes 4444",
        b"ap4x" => "ProRes 4444 XQ",
        b"aprn" | b"aprh" => "ProRes RAW",
        b"AVdn" => "DNxHD",
        b"AVdh" => dnxhr(super::find(entry, b"ADHR").and_then(|at| {
            let cid = entry.get(at + 8..at + 12)?;
            Some(u32::from_be_bytes(cid.try_into().ok()?))
        })),
        b"CFHD" => "CineForm",
        b"CRAW" => "Canon Cinema RAW Light",
        b"apv1" => "APV",
        b"mp4v" => match super::isobmff::object_type(entry) {
            Some(0x60..=0x65) => "MPEG-2",
            Some(0x6A) => "MPEG-1",
            Some(0x6C) => "Motion JPEG",
            _ => "MPEG-4 Visual",
        },
        b"encv" => "Encrypted video",
        b"v210" | b"v216" | b"v308" | b"v408" | b"v410" | b"2vuy" | b"yuv2" | b"raw " | b"r210"
        | b"b64a" | b"b48r" | b"\0\0\0\0" => "Uncompressed video",
        code => return video_any_case(*code),
    };
    name.into()
}

fn video_any_case(code: [u8; 4]) -> String {
    let name = match &code.map(|b| b.to_ascii_lowercase()) {
        b"avc1" | b"avc2" | b"avc3" | b"avc4" | b"h264" | b"x264" | b"davc" => "H.264",
        [b'a', b'i', _, _] => "H.264 (AVC-Intra)",
        b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" | b"hevc" | b"h265" | b"x265" => "HEVC (H.265)",
        b"vvc1" | b"vvi1" => "VVC (H.266)",
        b"av01" => "AV1",
        b"vp80" | b"vp08" => "VP8",
        b"vp90" | b"vp09" => "VP9",
        b"xvid" | b"divx" | b"dx50" | b"fmp4" | b"mp4s" => "MPEG-4 Visual",
        b"mpg1" | b"mp1v" | b"m1v " => "MPEG-1",
        b"mpg2" | b"mp2v" | b"m2v1" | b"mpeg" => "MPEG-2",
        [b'h', b'd', b'v', _] => "MPEG-2 (HDV)",
        [b'x', b'd', b'v' | b'5' | b'h', _] => "MPEG-2 (XDCAM)",
        [b'm', b'x', b'3' | b'4' | b'5', b'n' | b'p'] => "MPEG-2 (IMX)",
        b"dvsd" | b"dvhd" | b"dvsl" | b"dv25" | b"dv50" | b"dvc " | b"dvcp" | b"dvpp" | b"dv5n"
        | b"dv5p" => "DV",
        [b'd', b'v', b'h', _] => "DV (DVCPRO HD)",
        b"mjpg" | b"mjpa" | b"mjpb" | b"jpeg" | b"dmb1" => "Motion JPEG",
        b"mjp2" | b"j2k1" => "JPEG 2000",
        b"jxsm" => "JPEG XS",
        b"rle " | b"rle4" | b"rle8" => "Animation (RLE)",
        b"png " => "PNG video",
        [b'h', b'a', b'p', _] => "Hap",
        [b'b', b'r', _, _] => "Blackmagic RAW",
        b"ffv1" => "FFV1",
        b"hfyu" | b"ffvh" => "HuffYUV",
        [b'u', b'l', _, _] => "Ut Video",
        b"icod" => "Apple Intermediate",
        b"svq1" | b"svq3" => "Sorenson Video",
        b"cvid" => "Cinepak",
        b"wmv1" | b"wmv2" | b"wmv3" | b"wmva" => "Windows Media Video",
        b"wvc1" | b"vc-1" => "VC-1",
        b"uyvy" | b"yuy2" | b"yv12" | b"i420" | b"iyuv" | b"nv12" => "Uncompressed video",
        _ => return super::unlisted(&code),
    };
    name.into()
}

pub fn audio(code: [u8; 4], entry: &[u8]) -> String {
    let name = match &code {
        b"mp4a" => match super::isobmff::object_type(entry) {
            Some(0x69 | 0x6B) => "Audio: MP3",
            _ => "Audio: AAC",
        },
        b"sowt" | b"twos" | b"lpcm" | b"ipcm" | b"fpcm" | b"in24" | b"in32" | b"fl32" | b"fl64"
        | b"raw " | b"NONE" => "Audio: PCM",
        b"alac" => "Audio: Apple Lossless",
        b"ac-3" | b"ec-3" => "Audio: Dolby Digital",
        b"Opus" => "Audio: Opus",
        b"fLaC" => "Audio: FLAC",
        b".mp3" | b"ms\0U" => "Audio: MP3",
        code => return format!("Audio: {}", super::unlisted(code)),
    };
    name.into()
}
