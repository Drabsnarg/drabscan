//! The program's icon, drawn by code so that no picture file is needed: three
//! rings around one live point, opened into a disk map, with one slice lit. The
//! small sizes have simpler drawings of their own, so that they stay crisp. The
//! build scripts use this file too.

pub const SIZE: u32 = 64;

type Rgb = [u8; 3];
const ABYSS: Rgb = [8, 32, 43];
const TRENCH: Rgb = [23, 64, 78];
const DEPTH: Rgb = [47, 127, 142];
const SHOAL: Rgb = [91, 184, 196];
const FOAM: Rgb = [205, 235, 230];
const LIVE: Rgb = [61, 240, 160];
const LAMP: Rgb = [245, 176, 64];
const CREAM: Rgb = [236, 229, 210];

/// Part of a ring: its radii, where it starts and ends in degrees clockwise
/// from the top, and its colour. Equal ends make a ring with no cut.
struct Slice(f32, f32, f32, f32, Rgb);

/// One drawing of the mark, on a square tile `side` units wide.
struct Master {
    side: f32,
    /// Units of the tile to one unit of the mark.
    scale: f32,
    corner: f32,
    rim: f32,
    /// The width of the gaps between slices.
    cut: f32,
    core: f32,
    dot: f32,
    slices: &'static [Slice],
}

/// For 64 pixels and up.
const FULL: Master = Master {
    side: 1024.0,
    scale: 8.1,
    corner: 230.0,
    rim: 8.0,
    cut: 3.0,
    core: 5.5,
    dot: 2.2,
    slices: &[
        Slice(10.5, 18.5, 0.0, 360.0, DEPTH),
        Slice(21.5, 30.5, 0.0, 95.0, SHOAL),
        Slice(21.5, 30.5, 95.0, 180.0, SHOAL),
        Slice(21.5, 30.5, 180.0, 270.0, SHOAL),
        Slice(33.5, 44.5, 0.0, 50.0, FOAM),
        Slice(33.5, 44.5, 50.0, 95.0, LAMP),
        Slice(33.5, 44.5, 95.0, 180.0, FOAM),
    ],
};

/// For 32 to 48 pixels: the same, but thicker.
const MEDIUM: Master = Master {
    side: 32.0,
    scale: 1.0,
    corner: 7.2,
    rim: 0.8,
    cut: 1.0,
    core: 2.3,
    dot: 0.9,
    slices: &[
        Slice(3.9, 6.4, 0.0, 360.0, DEPTH),
        Slice(7.6, 10.3, 0.0, 95.0, SHOAL),
        Slice(7.6, 10.3, 95.0, 180.0, SHOAL),
        Slice(7.6, 10.3, 180.0, 270.0, SHOAL),
        Slice(11.5, 14.2, 0.0, 50.0, FOAM),
        Slice(11.5, 14.2, 50.0, 95.0, LAMP),
        Slice(11.5, 14.2, 95.0, 180.0, FOAM),
    ],
};

/// For anything smaller: two rings.
const SMALL: Master = Master {
    side: 16.0,
    scale: 1.0,
    corner: 3.6,
    rim: 0.5,
    cut: 0.7,
    core: 1.6,
    dot: 0.55,
    slices: &[
        Slice(3.0, 4.7, 0.0, 0.0, SHOAL),
        Slice(5.6, 7.4, 0.0, 45.0, FOAM),
        Slice(5.6, 7.4, 45.0, 100.0, LAMP),
        Slice(5.6, 7.4, 100.0, 180.0, FOAM),
    ],
};

impl Slice {
    /// Whether a point is on it, `x` and `y` being from the centre. The cuts
    /// have parallel sides, so half of each is measured from the line it is on.
    fn covers(&self, x: f32, y: f32, cut: f32) -> bool {
        let &Slice(inner, outer, from, to, _) = self;
        if !(inner..=outer).contains(&x.hypot(y)) {
            return false;
        }
        // How far clockwise a point lies from the line at an angle.
        let past = |degrees: f32| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            x * cos + y * sin
        };
        match to - from {
            0.0 => true,
            360.0 => y > 0.0 || x.abs() >= cut / 2.0,
            _ => past(from) >= cut / 2.0 && past(to) <= -cut / 2.0,
        }
    }
}

impl Master {
    fn colour(&self, x: f32, y: f32) -> Option<Rgb> {
        // How deep inside the edge of a tile with round corners this is.
        let half = self.side / 2.0;
        let (x, y) = (x - half, y - half);
        let flat = half - self.corner;
        let (over_x, over_y) = (x.abs() - flat, y.abs() - flat);
        let round = over_x.max(0.0).hypot(over_y.max(0.0)) + over_x.max(over_y).min(0.0);
        let depth = self.corner - round;
        if depth < 0.0 {
            return None;
        }
        let (x, y) = (x / self.scale, y / self.scale);
        let from_centre = x.hypot(y);
        Some(if from_centre <= self.dot {
            CREAM
        } else if from_centre <= self.core {
            LIVE
        } else if let Some(slice) = self.slices.iter().find(|s| s.covers(x, y, self.cut)) {
            slice.4
        } else if depth <= self.rim {
            TRENCH
        } else {
            ABYSS
        })
    }
}

/// Red, green, blue and alpha for a square picture `size` pixels wide.
pub fn pixels(size: u32) -> Vec<u8> {
    draw(size, 1.0)
}

/// The same with the clear border that a Mac keeps around its icons.
#[allow(dead_code)]
pub fn mac_pixels(size: u32) -> Vec<u8> {
    // Small ones give up less of their room.
    let part = match size {
        ..32 => 14.0 / 16.0,
        32..64 => 26.8 / 32.0,
        _ => 824.0 / 1024.0,
    };
    draw(size, part)
}

fn draw(size: u32, part: f32) -> Vec<u8> {
    const SAMPLES: u32 = 8;
    let master = match size {
        ..32 => &SMALL,
        32..64 => &MEDIUM,
        _ => &FULL,
    };
    let whole = size as f32;
    let margin = whole * (1.0 - part) / 2.0;
    let scale = master.side / (whole * part);
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0u32; 3];
            let mut covered = 0;
            for sample in 0..SAMPLES * SAMPLES {
                let step = |n: u32| (n as f32 + 0.5) / SAMPLES as f32;
                let px = x as f32 + step(sample % SAMPLES);
                let py = y as f32 + step(sample / SAMPLES);
                let Some(colour) = master.colour((px - margin) * scale, (py - margin) * scale)
                else {
                    continue;
                };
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
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 128, 256];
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

    fn at(pixels: &[u8], size: usize, x: f32, y: f32) -> [u8; 4] {
        let place = |part: f32| (part * size as f32) as usize;
        let from = (place(y) * size + place(x)) * 4;
        pixels[from..from + 4].try_into().unwrap()
    }

    #[test]
    fn every_size_shows_the_tile_the_point_and_the_lit_slice() {
        let solid = |[r, g, b]: Rgb| [r, g, b, 255];
        for size in [16, 32, 64, 256] {
            let pixels = pixels(size);
            let side = size as usize;
            assert_eq!(pixels.len(), side * side * 4);
            assert_eq!(at(&pixels, side, 0.0, 0.0)[3], 0, "{size}: a clear corner");
            // Just right of the centre dot, and on the outer ring at 72 degrees.
            assert_eq!(at(&pixels, side, 0.12, 0.5), solid(ABYSS), "{size}: open to the left");
            let (sin, cos) = 72f32.to_radians().sin_cos();
            let far = if size == 16 {
                6.5 / 16.0
            } else if size < 64 {
                12.8 / 32.0
            } else {
                39.0 * 8.1 / 1024.0
            };
            let lit = at(&pixels, side, 0.5 + sin * far, 0.5 - cos * far);
            let near = lit.iter().zip(solid(LAMP)).all(|(&a, b)| a.abs_diff(b) < 40);
            assert!(near, "{size}: {lit:?}");
        }
        assert_eq!(at(&pixels(256), 256, 0.525, 0.5), solid(LIVE));
        assert_eq!(at(&pixels(256), 256, 0.5, 0.5), solid(CREAM));
    }

    #[test]
    fn a_mac_icon_has_a_clear_border() {
        let pixels = mac_pixels(128);
        assert_eq!(at(&pixels, 128, 0.05, 0.5)[3], 0);
        assert_eq!(at(&pixels, 128, 0.15, 0.5)[3], 255);
    }

    #[test]
    fn the_ico_file_lists_every_size() {
        let ico = ico();
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 9, 0]);
        let last = 6 + 16 * 8;
        let length = u32::from_le_bytes(ico[last + 8..last + 12].try_into().unwrap());
        let offset = u32::from_le_bytes(ico[last + 12..last + 16].try_into().unwrap());
        assert_eq!((offset + length) as usize, ico.len());
    }
}
