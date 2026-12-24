//! Writes the icon the window draws for itself as the PNG pictures that
//! `iconutil` turns into a Mac `.icns` file. `scripts/build-mac.sh` builds this
//! with `rustc` alone and runs it: `mac-icon <folder>.iconset`. With `linux`
//! after that it writes the sizes a Linux desktop looks for instead.

#[allow(dead_code)]
#[path = "../window/src/icon.rs"]
mod icon;

use std::path::PathBuf;

fn main() -> std::io::Result<()> {
    let folder = PathBuf::from(std::env::args_os().nth(1).expect("the iconset folder"));
    std::fs::create_dir_all(&folder)?;
    if std::env::args_os().nth(2).is_some_and(|word| word == "linux") {
        for side in [16u32, 24, 32, 48, 64, 128, 256, 512] {
            std::fs::write(folder.join(format!("{side}.png")), png(side, &icon::pixels(side)))?;
        }
        return Ok(());
    }
    for side in [16u32, 32, 128, 256, 512] {
        for (scale, mark) in [(1, ""), (2, "@2x")] {
            let name = format!("icon_{side}x{side}{mark}.png");
            let size = side * scale;
            std::fs::write(folder.join(name), png(size, &icon::mac_pixels(size)))?;
        }
    }
    Ok(())
}

/// A square PNG of red, green, blue and alpha, stored without compression,
/// which `iconutil` reads like any other.
fn png(size: u32, pixels: &[u8]) -> Vec<u8> {
    // Each row starts with the number of its filter: none.
    let mut rows = Vec::new();
    for row in pixels.chunks(size as usize * 4) {
        rows.push(0);
        rows.extend_from_slice(row);
    }
    // A zlib stream of stored blocks, closed by the Adler-32 sum of the rows.
    let mut data = vec![0x78, 0x01];
    let mut blocks = rows.chunks(0xffff).peekable();
    while let Some(block) = blocks.next() {
        let length = block.len() as u16;
        data.push(u8::from(blocks.peek().is_none()));
        data.extend(length.to_le_bytes());
        data.extend((!length).to_le_bytes());
        data.extend_from_slice(block);
    }
    let (a, b) = rows.iter().fold((1u32, 0u32), |(a, b), &byte| {
        let a = (a + u32::from(byte)) % 65521;
        (a, (b + a) % 65521)
    });
    data.extend((b << 16 | a).to_be_bytes());

    let mut header = size.to_be_bytes().to_vec();
    header.extend(size.to_be_bytes());
    // Eight bits a channel, with alpha, not interlaced.
    header.extend([8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &data);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// One part of a PNG: its length, name, contents and CRC-32.
fn chunk(out: &mut Vec<u8>, name: &[u8; 4], body: &[u8]) {
    out.extend((body.len() as u32).to_be_bytes());
    let from = out.len();
    out.extend_from_slice(name);
    out.extend_from_slice(body);
    let crc = !out[from..].iter().fold(!0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg()))
    });
    out.extend(crc.to_be_bytes());
}
