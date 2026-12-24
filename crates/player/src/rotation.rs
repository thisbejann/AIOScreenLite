use image::{Rgb, RgbImage};

use crate::panel::turn;

/// How far the finished picture is turned clockwise on the LCD: whole
/// degrees, 0 to 359. A fan can be mounted at any angle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rotation(u16);

impl Rotation {
    pub const NONE: Self = Self(0);

    /// Any whole number of degrees; -5 is 355.
    pub fn from_degrees(degrees: i32) -> Self {
        Self(degrees.rem_euclid(360) as u16)
    }

    pub fn degrees(self) -> u32 {
        u32::from(self.0)
    }

    pub fn is_none(self) -> bool {
        self == Self::NONE
    }

    /// `picture` turned about its centre. It keeps its size, so its corners
    /// can turn out of view; where nothing turns in, it is black.
    pub fn turn(self, picture: RgbImage) -> RgbImage {
        self.turn_over(picture, 0)
    }

    /// [`turn`](Self::turn), with `outside` as the level of every channel
    /// where nothing turns in.
    pub(crate) fn turn_over(self, picture: RgbImage, outside: u8) -> RgbImage {
        let (w, h) = picture.dimensions();
        match self.0 {
            0 | 180 => return turn(picture, self.degrees()),
            90 | 270 if w == h => return turn(picture, self.degrees()),
            _ => {}
        }
        let (sin, cos) = f64::from(self.0).to_radians().sin_cos();
        // Pixel centres sit half a pixel in, so the middle is between pixels.
        let (cx, cy) = (f64::from(w - 1) / 2.0, f64::from(h - 1) / 2.0);
        let level = |x: i64, y: i64, channel: usize| {
            let inside = (0..i64::from(w)).contains(&x) && (0..i64::from(h)).contains(&y);
            f64::from(if inside {
                picture.get_pixel(x as u32, y as u32).0[channel]
            } else {
                outside
            })
        };
        RgbImage::from_fn(w, h, |x, y| {
            // Where this pixel comes from: turned back, between four pixels.
            let (dx, dy) = (f64::from(x) - cx, f64::from(y) - cy);
            let (sx, sy) = (dx * cos + dy * sin + cx, dy * cos - dx * sin + cy);
            let (left, top) = (sx.floor(), sy.floor());
            let (fx, fy) = (sx - left, sy - top);
            let (left, top) = (left as i64, top as i64);
            Rgb(std::array::from_fn(|c| {
                let upper = level(left, top, c) * (1.0 - fx) + level(left + 1, top, c) * fx;
                let lower = level(left, top + 1, c) * (1.0 - fx) + level(left + 1, top + 1, c) * fx;
                (upper * (1.0 - fy) + lower * fy).round() as u8
            }))
        })
    }
}
