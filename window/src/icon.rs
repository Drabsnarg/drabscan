//! drabscan's icon, drawn by code so that no picture file is needed: a ring in
//! four uneven slices with a small square in the middle. The build script uses
//! this file too.

pub const SIZE: u32 = 64;

/// Red, green, blue and alpha for a square picture `size` pixels wide.
pub fn pixels(size: u32) -> Vec<u8> {
    // Where each slice ends, as a part of a turn, and its colour.
    const SLICES: [(f32, [u8; 3]); 4] = [
        (0.42, [240, 171, 68]),
        (0.66, [63, 184, 175]),
        (0.84, [226, 107, 99]),
        (1.00, [150, 132, 214]),
    ];
    const SAMPLES: u32 = 4;
    let middle = size as f32 / 2.0;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0u32; 3];
            let mut covered = 0;
            for sample in 0..SAMPLES * SAMPLES {
                let step = |n: u32| (n as f32 + 0.5) / SAMPLES as f32;
                let dx = (x as f32 + step(sample % SAMPLES) - middle) / middle;
                let dy = (y as f32 + step(sample / SAMPLES) - middle) / middle;
                let radius = dx.hypot(dy);
                let turn = (dx.atan2(-dy) / std::f32::consts::TAU).rem_euclid(1.0);
                let colour = if (0.50..=0.96).contains(&radius) {
                    SLICES.iter().find(|(end, _)| turn < *end).map(|&(_, c)| c)
                } else if dx.abs().max(dy.abs()) <= 0.2 {
                    Some([236, 232, 222])
                } else {
                    None
                };
                if let Some(colour) = colour {
                    covered += 1;
                    for (total, part) in sum.iter_mut().zip(colour) {
                        *total += u32::from(part);
                    }
                }
            }
            out.extend(sum.map(|total| (total / covered.max(1)) as u8));
            out.push((covered * 255 / (SAMPLES * SAMPLES)) as u8);
        }
    }
    out
}

/// The same picture as a Windows `.ico` file, in the sizes Windows asks for.
pub fn ico() -> Vec<u8> {
    let sizes = [16u32, 32, 48, 256];
    let images: Vec<_> = sizes.iter().map(|&s| bitmap(s)).collect();
    let mut out = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut offset = 6 + 16 * sizes.len();
    for (&size, image) in sizes.iter().zip(&images) {
        // A side of 256 is written as 0.
        out.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        out.extend((image.len() as u32).to_le_bytes());
        out.extend((offset as u32).to_le_bytes());
        offset += image.len();
    }
    out.extend(images.into_iter().flatten());
    out
}

/// One picture the way an icon file holds it: bottom row first, blue before red,
/// followed by a mask that 32-bit pictures leave empty.
fn bitmap(size: u32) -> Vec<u8> {
    let mut out = 40u32.to_le_bytes().to_vec();
    out.extend(size.to_le_bytes());
    // The height counts the picture and the mask.
    out.extend((size * 2).to_le_bytes());
    out.extend([1, 0, 32, 0]);
    out.extend([0; 24]);
    let pixels = pixels(size);
    for row in pixels.chunks(size as usize * 4).rev() {
        for p in row.chunks(4) {
            out.extend([p[2], p[1], p[0], p[3]]);
        }
    }
    let mask_row = size.div_ceil(32) as usize * 4;
    out.resize(out.len() + mask_row * size as usize, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_has_a_clear_corner_and_a_solid_ring() {
        let pixels = pixels(64);
        assert_eq!(pixels.len(), 64 * 64 * 4);
        assert_eq!(pixels[3], 0);
        let ring = (32 * 64 + 8) * 4;
        assert_eq!(pixels[ring + 3], 255);
    }

    #[test]
    fn the_ico_file_lists_every_size() {
        let ico = ico();
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 4, 0]);
        let last = 6 + 16 * 3;
        let length = u32::from_le_bytes(ico[last + 8..last + 12].try_into().unwrap());
        let offset = u32::from_le_bytes(ico[last + 12..last + 16].try_into().unwrap());
        assert_eq!((offset + length) as usize, ico.len());
    }
}
