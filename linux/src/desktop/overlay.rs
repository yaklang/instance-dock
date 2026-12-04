//! Screenshot annotations for computer-use feedback.
//!
//! Linux compositors do not provide a portable click-through overlay surface.
//! X11 has override-redirect windows; Wayland (GNOME) intentionally blocks
//! global overlay placement. YTray therefore draws the cursor and target
//! highlight into the captured image. This keeps the evidence exact on both
//! backends and never covers the live UI's interactive content.

use image::{Rgba, RgbaImage};

#[derive(Debug, Clone, Copy)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

type Point = (i32, i32);

fn blend(image: &mut RgbaImage, x: i32, y: i32, color: Rgba<u8>) {
    if x < 0 || y < 0 || x >= image.width() as i32 || y >= image.height() as i32 {
        return;
    }
    let pixel = image.get_pixel_mut(x as u32, y as u32);
    if color[3] == 255 {
        *pixel = color;
    } else {
        let alpha = u16::from(color[3]);
        for index in 0..3 {
            pixel[index] = ((u16::from(pixel[index]) * (255 - alpha)
                + u16::from(color[index]) * alpha)
                / 255) as u8;
        }
        pixel[3] = 255;
    }
}

fn line(image: &mut RgbaImage, from: Point, to: Point, color: Rgba<u8>, width: i32) {
    let (mut x0, mut y0) = from;
    let (x1, y1) = to;
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut error = dx + dy;
    loop {
        for oy in -width..=width {
            for ox in -width..=width {
                blend(image, x0 + ox, y0 + oy, color);
            }
        }
        if x0 == x1 && y0 == y1 {
            break;
        }
        let doubled = 2 * error;
        if doubled >= dy {
            error += dy;
            x0 += sx;
        }
        if doubled <= dx {
            error += dx;
            y0 += sy;
        }
    }
}

fn fill_polygon(image: &mut RgbaImage, points: &[Point], color: Rgba<u8>) {
    if points.len() < 3 {
        return;
    }
    let min_y = points.iter().map(|point| point.1).min().unwrap_or(0);
    let max_y = points.iter().map(|point| point.1).max().unwrap_or(0);
    for y in min_y..=max_y {
        let mut intersections = Vec::new();
        for index in 0..points.len() {
            let (x0, y0) = points[index];
            let (x1, y1) = points[(index + 1) % points.len()];
            if (y0 <= y && y1 > y) || (y1 <= y && y0 > y) {
                let x = f64::from(x0)
                    + (f64::from(y) - f64::from(y0)) * f64::from(x1 - x0) / f64::from(y1 - y0);
                intersections.push(x.round() as i32);
            }
        }
        intersections.sort_unstable();
        for pair in intersections.chunks(2) {
            if let [left, right] = pair {
                for x in *left..=*right {
                    blend(image, x, y, color);
                }
            }
        }
    }
}

fn circle(image: &mut RgbaImage, center: Point, radius: i32, color: Rgba<u8>, width: i32) {
    let steps = (radius.max(1) * 12) as usize;
    let mut previous = None;
    for step in 0..=steps {
        let angle = std::f64::consts::TAU * step as f64 / steps as f64;
        let point = (
            center.0 + (angle.cos() * f64::from(radius)).round() as i32,
            center.1 + (angle.sin() * f64::from(radius)).round() as i32,
        );
        if let Some(previous) = previous {
            line(image, previous, point, color, width);
        }
        previous = Some(point);
    }
}

/// Draw a white arrow with a black outline and an terracotta focus ring. The tip is
/// the exact logical click point, so the marker never hides the target pixel.
pub fn draw_cursor(image: &mut RgbaImage, x: f64, y: f64, scale: f64) {
    let scale = scale.max(1.0);
    let px = (x * scale).round() as i32;
    let py = (y * scale).round() as i32;
    let s = scale.max(1.0);
    let points = [
        (0.0, 0.0),
        (0.0, 22.0),
        (5.0, 17.0),
        (9.0, 27.0),
        (13.0, 25.0),
        (9.0, 15.0),
        (17.0, 15.0),
    ]
    .map(|(x, y)| (px + (x * s).round() as i32, py + (y * s).round() as i32));
    let outline = Rgba([16, 18, 20, 255]);
    let white = Rgba([255, 255, 255, 255]);
    fill_polygon(image, &points, white);
    for index in 0..points.len() {
        line(
            image,
            points[index],
            points[(index + 1) % points.len()],
            outline,
            (1.0 * s).round() as i32,
        );
    }
    // Terracotta ring matches the Windows/macOS feedback palette.
    circle(
        image,
        (px, py),
        (9.0 * s).round() as i32,
        Rgba([201, 107, 80, 210]),
        (1.0 * s).round() as i32,
    );
}

/// Draw a terracotta target border outside the window content.
pub fn draw_target(image: &mut RgbaImage, rect: Rect, scale: f64) {
    let scale = scale.max(1.0);
    let x = (rect.x * scale).round() as i32;
    let y = (rect.y * scale).round() as i32;
    let width = (rect.width * scale).round() as i32;
    let height = (rect.height * scale).round() as i32;
    if width <= 0 || height <= 0 {
        return;
    }
    let terracotta = Rgba([201, 107, 80, 255]);
    let dark = Rgba([8, 10, 12, 255]);
    let left = x - 2;
    let top = y - 2;
    let right = x + width + 1;
    let bottom = y + height + 1;
    for (from, to) in [
        ((left, top), (right, top)),
        ((right, top), (right, bottom)),
        ((right, bottom), (left, bottom)),
        ((left, bottom), (left, top)),
    ] {
        line(image, from, to, dark, (1.0 * scale).round() as i32);
        line(image, from, to, terracotta, (2.0 * scale).round() as i32);
    }
    // Corner tabs make the target obvious even when the screenshot is scaled.
    let tab = (10.0 * scale).round() as i32;
    for (x, y) in [
        (left, top),
        (right - tab, top),
        (left, bottom),
        (right - tab, bottom),
    ] {
        line(
            image,
            (x, y),
            (x + tab, y),
            terracotta,
            (2.0 * scale).round() as i32,
        );
    }
}

/// Return the cursor position for tests and `desktop_status`.
pub fn pixel_position(x: f64, y: f64, scale: f64) -> (i32, i32) {
    ((x * scale).round() as i32, (y * scale).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_marks_the_exact_tip() {
        let mut image = RgbaImage::from_pixel(100, 100, Rgba([255, 255, 255, 255]));
        draw_cursor(&mut image, 20.0, 30.0, 2.0);
        // The arrow tip is the exact click point; the terracotta ring surrounds it.
        assert_eq!(image.get_pixel(40, 60), &Rgba([16, 18, 20, 255]));
        let ring = image.get_pixel(40, 78);
        assert!(ring[0] >= 190 && ring[1] < 160, "ring={ring:?}");
    }

    #[test]
    fn target_border_does_not_cover_interior() {
        let mut image = RgbaImage::from_pixel(100, 100, Rgba([255, 255, 255, 255]));
        draw_target(
            &mut image,
            Rect {
                x: 10.0,
                y: 10.0,
                width: 30.0,
                height: 20.0,
            },
            1.0,
        );
        assert_eq!(image.get_pixel(20, 20), &Rgba([255, 255, 255, 255]));
        // Border is terracotta with a dark outer edge; the interior is untouched.
        let border = image.get_pixel(8, 10);
        assert!(border[0] > 200 && border[1] < 160, "border={border:?}");
    }
}
