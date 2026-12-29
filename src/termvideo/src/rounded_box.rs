//! A box with round corners, for the marks of a frame that can start between two
//! pixels.

use crate::layout::{to_pixels, PixelBox};

/// A box with round corners. Each length is in pixels, and it can have a fraction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoundedBox {
    /// The column and the row of the middle of the box.
    middle: (f64, f64),
    /// Half the width and half the height.
    half: (f64, f64),
    /// The radius of the corners.
    radius: f64,
}

impl RoundedBox {
    /// The box that has the pixels of `area` and corners of `radius`. A radius that
    /// is larger than half the shorter side becomes that half.
    pub fn new(area: PixelBox, radius: f64) -> Self {
        let axis = |start: u32, end: u32| {
            let (start, end) = (f64::from(start), f64::from(end));
            ((start + end) / 2.0, (end - start) / 2.0)
        };
        let (column, half_width) = axis(area.left, area.right);
        let (row, half_height) = axis(area.top, area.bottom);
        Self {
            middle: (column, row),
            half: (half_width, half_height),
            radius: radius.min(half_width).min(half_height),
        }
    }

    /// This box, `right` pixels to the right and `down` pixels down.
    pub fn moved(self, right: f64, down: f64) -> Self {
        Self {
            middle: (self.middle.0 + right, self.middle.1 + down),
            ..self
        }
    }

    /// The pixels that are in the box or at most `margin` pixels outside it. A pixel
    /// above the frame or to the left of it is not in the answer.
    pub fn area(&self, margin: f64) -> PixelBox {
        let start = |middle: f64, half: f64| to_pixels((middle - half - margin).floor());
        let end = |middle: f64, half: f64| to_pixels((middle + half + margin).ceil());
        PixelBox {
            left: start(self.middle.0, self.half.0),
            top: start(self.middle.1, self.half.1),
            right: end(self.middle.0, self.half.0),
            bottom: end(self.middle.1, self.half.1),
        }
    }

    /// The distance from the middle of the pixel at `(x, y)` to the edge of the box.
    /// It is below 0 for a pixel in the box.
    pub fn distance(&self, (x, y): (u32, u32)) -> f64 {
        // How far the pixel is outside the box without its corner parts.
        let outside = |place: u32, middle: f64, half: f64| {
            (f64::from(place) + 0.5 - middle).abs() - (half - self.radius)
        };
        let right = outside(x, self.middle.0, self.half.0);
        let down = outside(y, self.middle.1, self.half.1);
        right.max(0.0).hypot(down.max(0.0)) + right.max(down).min(0.0) - self.radius
    }

    /// The part of the pixel at `(x, y)` that the box covers, from 0 to 1.
    pub fn coverage(&self, place: (u32, u32)) -> f64 {
        coverage(self.distance(place))
    }
}

/// The part of a pixel that a mark covers, from 0 to 1. `distance` is the distance
/// from the middle of the pixel to the edge of the mark, and it is below 0 in the
/// mark. For an edge between two pixels, the part is exactly 0 or 1.
pub fn coverage(distance: f64) -> f64 {
    (0.5 - distance).clamp(0.0, 1.0)
}
