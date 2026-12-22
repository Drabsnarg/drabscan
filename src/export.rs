//! Lists saved for use in a spreadsheet. Nothing here replaces a file.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Comma separated, with a mark at the start so that Excel reads accents.
pub fn csv(headers: &[&str], rows: impl IntoIterator<Item = Vec<String>>) -> String {
    let mut out = String::from("\u{FEFF}");
    let mut line = |cells: &mut dyn Iterator<Item = &str>| {
        let cells: Vec<_> = cells.map(cell).collect();
        out.push_str(&cells.join(","));
        out.push_str("\r\n");
    };
    line(&mut headers.iter().copied());
    for row in rows {
        line(&mut row.iter().map(String::as_str));
    }
    out
}

fn cell(text: &str) -> String {
    // A spreadsheet would run a name such as `=1+1.txt` as a formula.
    let formula = text.starts_with(['=', '+', '-', '@', '\t', '\r']);
    let text = if formula { format!("'{text}") } else { text.into() };
    if text.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

/// Writes a new file. If `wanted` exists, `name (2)` and so on is used instead,
/// and the path that was written is returned.
pub fn save_new(wanted: &Path, text: &str) -> io::Result<PathBuf> {
    let stem = wanted.file_stem().unwrap_or_default();
    for number in 1..1000 {
        let path = if number == 1 {
            wanted.to_path_buf()
        } else {
            let mut name = stem.to_os_string();
            name.push(format!(" ({number})"));
            if let Some(extension) = wanted.extension() {
                name.push(".");
                name.push(extension);
            }
            wanted.with_file_name(name)
        };
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(text.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}
