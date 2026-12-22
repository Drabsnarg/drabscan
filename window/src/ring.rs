//! Drawing the ring, and finding the slice under the pointer.

use drabscan::map::{Item, Slice};
use eframe::egui::{Color32, Mesh, Painter, Pos2, Shape, Stroke, Vec2, vec2};
use std::f32::consts::TAU;

pub const LEVELS: usize = 4;

pub struct Geometry {
    pub centre: Pos2,
    /// The radius of the hole in the middle.
    pub hole: f32,
    pub width: f32,
}

impl Geometry {
    pub fn fitting(centre: Pos2, radius: f32) -> Geometry {
        let hole = radius * 0.34;
        Geometry { centre, hole, width: (radius - hole) / LEVELS as f32 }
    }

    /// The point at `turn`, a part of a full circle clockwise from the top.
    pub fn point(&self, turn: f32, radius: f32) -> Pos2 {
        let (sin, cos) = (turn * TAU).sin_cos();
        self.centre + vec2(sin, -cos) * radius
    }

    pub fn in_hole(&self, at: Pos2) -> bool {
        (at - self.centre).length() < self.hole
    }

    pub fn hit(&self, slices: &[Slice], at: Pos2) -> Option<Slice> {
        let from: Vec2 = at - self.centre;
        let beyond = from.length() - self.hole;
        if beyond < 0.0 {
            return None;
        }
        let level = (beyond / self.width) as usize + 1;
        let turn = f64::from((from.x.atan2(-from.y) / TAU).rem_euclid(1.0));
        slices.iter().find(|s| s.level == level && s.start <= turn && turn < s.end).copied()
    }
}

/// Branches take these in turn, so neighbours never match.
const HUES: [[u8; 3]; 7] = [
    [240, 171, 68],
    [63, 184, 175],
    [226, 107, 99],
    [150, 132, 214],
    [132, 178, 96],
    [86, 152, 214],
    [214, 122, 168],
];

pub fn colour(slice: &Slice) -> Color32 {
    let [r, g, b] = match slice.item {
        // The leftovers keep their branch's colour, washed out.
        Item::Rest { .. } if slice.level > 1 => HUES[slice.top % HUES.len()].map(|c| c / 3 + 52),
        Item::Rest { .. } => [92, 96, 108],
        _ => HUES[slice.top % HUES.len()],
    };
    // Fainter further out, and files a little fainter than folders.
    let mut light = 1.0 - 0.13 * (slice.level - 1) as f32;
    if matches!(slice.item, Item::File { .. }) {
        light *= 0.82;
    }
    let shade = |c: u8| (f32::from(c) * light) as u8;
    Color32::from_rgb(shade(r), shade(g), shade(b))
}

pub fn paint(
    painter: &Painter,
    shape: &Geometry,
    slices: &[Slice],
    under: Option<Item>,
    background: Color32,
) {
    for slice in slices {
        let inner = shape.hole + shape.width * (slice.level - 1) as f32;
        let outer = inner + shape.width;
        let (start, end) = (slice.start as f32, slice.end as f32);
        let mut fill = colour(slice);
        if under == Some(slice.item) {
            fill = fill.lerp_to_gamma(Color32::WHITE, 0.35);
        }
        let steps = (((end - start) * 180.0).ceil() as usize).max(1);
        let turns = (0..=steps).map(|i| start + (end - start) * i as f32 / steps as f32);
        let mut mesh = Mesh::default();
        for (i, turn) in turns.clone().enumerate() {
            mesh.colored_vertex(shape.point(turn, inner), fill);
            mesh.colored_vertex(shape.point(turn, outer), fill);
            if i > 0 {
                let at = (i * 2) as u32;
                mesh.add_triangle(at - 2, at - 1, at);
                mesh.add_triangle(at - 1, at + 1, at);
            }
        }
        painter.add(Shape::mesh(mesh));
        // A line in the background colour keeps neighbours apart and smooths
        // edges. On a sliver it would cover the slice itself.
        if (end - start) * TAU * inner > 6.0 {
            let mut edge: Vec<_> = turns.clone().map(|t| shape.point(t, outer)).collect();
            edge.extend(turns.rev().map(|t| shape.point(t, inner)));
            painter.add(Shape::closed_line(edge, Stroke::new(1.5, background)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    fn slice(level: usize, start: f64, end: f64, folder: usize) -> Slice {
        Slice { level, start, end, size: 1, item: Item::Folder(folder), top: 0 }
    }

    #[test]
    fn the_pointer_finds_the_slice_under_it() {
        let shape = Geometry::fitting(pos2(100.0, 100.0), 100.0);
        let slices = [slice(1, 0.0, 0.5, 1), slice(1, 0.5, 1.0, 2), slice(2, 0.0, 0.25, 3)];
        let at = |x, y| shape.hit(&slices, pos2(x, y)).map(|s| s.item);
        // Right of the centre is a quarter turn, left is three quarters.
        assert_eq!(at(140.0, 101.0), Some(Item::Folder(1)));
        assert_eq!(at(60.0, 100.0), Some(Item::Folder(2)));
        assert_eq!(at(140.0, 70.0), Some(Item::Folder(1)));
        assert_eq!(at(150.0, 70.0), Some(Item::Folder(3)));
        assert_eq!(at(101.0, 100.0), None);
        assert_eq!(at(300.0, 100.0), None);
        assert!(shape.in_hole(pos2(101.0, 100.0)));
    }
}
