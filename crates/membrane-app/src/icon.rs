//! The app icon, drawn in code so no image files are needed: the dark rounded square with
//! an "M" that the About bar shows. Used for the window, the tray and the menu entry.

/// Straight RGBA pixels, `size` × `size`.
pub fn rgba(size: u32) -> Vec<u8> {
    const INK: [f32; 3] = [0x1D as f32, 0x24 as f32, 0x20 as f32];
    let s = size as f32;
    let radius = 0.24 * s;
    let stroke = 0.115 * s;
    // The "M" as a polyline in 0..1 units.
    let m: [(f32, f32); 5] = [(0.29, 0.71), (0.29, 0.31), (0.5, 0.56), (0.71, 0.31), (0.71, 0.71)];
    let m: Vec<(f32, f32)> = m.iter().map(|&(x, y)| (x * s, y * s)).collect();
    const SUB: u32 = 4;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let (mut fill, mut white) = (0u32, 0u32);
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let x = px as f32 + (sx as f32 + 0.5) / SUB as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / SUB as f32;
                    if !in_rounded_square(x, y, s, radius) {
                        continue;
                    }
                    fill += 1;
                    let d = m
                        .windows(2)
                        .map(|w| segment_distance((x, y), w[0], w[1]))
                        .fold(f32::MAX, f32::min);
                    if d <= stroke / 2.0 {
                        white += 1;
                    }
                }
            }
            let n = (SUB * SUB) as f32;
            let alpha = fill as f32 / n;
            let w = if fill == 0 { 0.0 } else { white as f32 / fill as f32 };
            for c in INK {
                out.push((c + (255.0 - c) * w).round() as u8);
            }
            out.push((alpha * 255.0).round() as u8);
        }
    }
    out
}

/// PNG file bytes of the icon (for the Linux menu entry).
#[cfg(not(windows))]
pub fn png(size: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut enc = png::Encoder::new(&mut bytes, size, size);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    if let Ok(mut w) = enc.write_header() {
        let _ = w.write_image_data(&rgba(size));
    }
    bytes
}

fn in_rounded_square(x: f32, y: f32, s: f32, r: f32) -> bool {
    let cx = x.clamp(r, s - r);
    let cy = y.clamp(r, s - r);
    (x - cx).powi(2) + (y - cy).powi(2) <= r * r
}

fn segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) };
    let (qx, qy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - qx).powi(2) + (p.1 - qy).powi(2)).sqrt()
}
