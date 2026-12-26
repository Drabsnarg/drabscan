//! Which type of file a name stands for, going by its ending alone.

/// The types that have a name of their own, and the endings that belong to
/// each. Every other ending is a type by itself.
pub const KINDS: [(&str, &str); 6] = [
    (
        "Video",
        "mov mp4 mxf m4v mkv avi mpg mpeg mts m2ts ts webm wmv flv r3d braw dv vob 3g2 3gp asf \
         crm divx f4v insv lrv m2p m2t m2v mk3d ogv qt tod",
    ),
    (
        "Audio",
        "wav aif aiff mp3 m4a aac flac ogg opus wma bwf w64 ac3 aifc caf m4b mka mp2 oga rf64",
    ),
    (
        "Pictures",
        "jpg jpeg png tif tiff gif bmp webp heic psd dpx exr raw cr2 cr3 nef arw dng ari avif \
         heif jxl orf raf rw2 svg",
    ),
    ("Documents", "pdf doc docx xls xlsx ppt pptx txt md rtf csv odt ods odp"),
    ("Archives", "zip 7z rar tar gz bz2 xz iso dmg"),
    ("Programs", "exe msi msix appx bat cmd ps1 dll deb pkg"),
];

/// The row for names without an ending, or with one that says nothing.
pub const NO_TYPE: &str = "Other: no file type";

/// Longer than this, what follows the last dot is part of a name.
const LONGEST: usize = 16;

/// What follows the last dot of a name, as it is written there. A dot in front
/// only hides a file.
pub(crate) fn ending(name: &[u8]) -> Option<&[u8]> {
    let dot = name.iter().rposition(|&b| b == b'.').filter(|&at| at > 0)?;
    Some(&name[dot + 1..])
}

/// The row of the type breakdown for an ending.
pub(crate) fn of_ending(ending: Option<&[u8]>) -> String {
    let ending = String::from_utf8_lossy(ending.unwrap_or_default()).to_lowercase();
    let says = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '+' | '~');
    if ending.is_empty() || ending.chars().count() > LONGEST || !ending.chars().all(says) {
        return NO_TYPE.into();
    }
    match KINDS.iter().find(|(_, endings)| endings.split_whitespace().any(|e| e == ending)) {
        Some((kind, _)) => (*kind).into(),
        None => format!(".{ending} files"),
    }
}
