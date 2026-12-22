//! The program's icon, drawn by code so that no picture file is needed: the
//! Drabsnarg mark, three rings around one live point, on a dark tile. The
//! build script uses this file too.

pub const SIZE: u32 = 64;

/// How far a point is from the edge of a D: flat at `left`, round about the
/// centre, on a grid 100 wide.
fn from_d(x: f32, y: f32, left: f32, radius: f32) -> f32 {
    if x >= 50.0 {
        return ((x - 50.0).hypot(y - 50.0) - radius).abs();
    }
    // Left of the centre it is three sides of a box with square corners.
    let out_x = left - x;
    let out_y = (y - 50.0).abs() - radius;
    out_x.max(out_y).abs()
}

/// The colour of the mark at a point on its own grid, if it paints there.
fn mark(x: f32, y: f32) -> Option<[u8; 3]> {
    let from_centre = (x - 50.0).hypot(y - 50.0);
    if from_centre <= 2.2 {
        Some([236, 229, 210])
    } else if from_centre <= 5.5 {
        Some([61, 240, 160])
    } else if from_d(x, y, 40.0, 12.0) <= 3.5 {
        Some([71, 124, 108])
    } else if from_d(x, y, 27.0, 26.0) <= 4.0 {
        Some([111, 168, 148])
    } else if from_d(x, y, 12.0, 40.0) <= 4.5 {
        Some([168, 216, 192])
    } else {
        None
    }
}

/// Red, green, blue and alpha for a square picture `size` pixels wide.
pub fn pixels(size: u32) -> Vec<u8> {
    const SAMPLES: u32 = 4;
    const PLATE: [u8; 3] = [17, 37, 31];
    let whole = size as f32;
    // As in the app icon: a tile with rounded corners, the mark 72% of it.
    let corner = whole * 230.0 / 1024.0;
    let margin = whole * 0.13;
    let scale = 100.0 / (whole - 2.0 * margin);
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0u32; 3];
            let mut covered = 0;
            for sample in 0..SAMPLES * SAMPLES {
                let step = |n: u32| (n as f32 + 0.5) / SAMPLES as f32;
                let px = x as f32 + step(sample % SAMPLES);
                let py = y as f32 + step(sample / SAMPLES);
                let past = |p: f32| (corner - p).max(p - (whole - corner)).max(0.0);
                if past(px).hypot(past(py)) > corner {
                    continue;
                }
                let colour = mark((px - margin) * scale, (py - margin) * scale).unwrap_or(PLATE);
                covered += 1;
                for (total, part) in sum.iter_mut().zip(colour) {
                    *total += u32::from(part);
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
        // The outer ring, left of the centre.
        let ring = (32 * 64 + 14) * 4;
        assert_eq!(pixels[ring + 3], 255);
        assert_eq!(pixels[ring + 1], 216);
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
