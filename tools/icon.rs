//! Draws FrameMaster's icon (a speed gauge in pink and violet on a dark rounded square) and writes
//! assets/logo.png and assets/app.ico (sizes 16-256, PNG inside). Run: cargo run --bin icon
use std::path::PathBuf;

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Colour of one point of the 256x256 icon (sampled several times per pixel for smooth edges).
fn sample(x: f32, y: f32) -> [f32; 4] {
    let s = 256.0;
    let (cx, cy) = (s / 2.0, s / 2.0 + 10.0);
    // rounded square
    let r = 52.0;
    let (qx, qy) = ((x - s / 2.0).abs() - (s / 2.0 - 8.0 - r), (y - s / 2.0).abs() - (s / 2.0 - 8.0 - r));
    let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
    if d > 0.0 {
        return [0.0; 4];
    }
    let mut c = mix([0.05, 0.06, 0.09], [0.09, 0.07, 0.14], y / s);
    if d > -3.0 {
        c = mix(c, [0.35, 0.22, 0.55], 0.7);
    }
    let pink = [1.0, 0.33, 0.52];
    let violet = [0.55, 0.42, 1.0];
    let (dx, dy) = (x - cx, y - cy);
    let dist = (dx * dx + dy * dy).sqrt();
    // angle measured clockwise from straight down, 0..360
    let mut ang = (-dx).atan2(dy).to_degrees();
    if ang < 0.0 {
        ang += 360.0;
    }
    // gauge track: from 45 deg to 315 deg (gap at the bottom)
    let (r_in, r_out) = (70.0, 92.0);
    if dist > r_in && dist < r_out && ang > 45.0 && ang < 315.0 {
        let t = (ang - 45.0) / 270.0;
        let lit = t < 0.82;
        let col = if lit { mix(pink, violet, t / 0.82) } else { [0.18, 0.2, 0.28] };
        c = col;
    }
    // soft glow around the lit arc
    if dist >= r_out && dist < r_out + 10.0 && ang > 45.0 && ang < 45.0 + 270.0 * 0.82 {
        let k = 1.0 - (dist - r_out) / 10.0;
        c = mix(c, mix(pink, violet, (ang - 45.0) / (270.0 * 0.82)), 0.35 * k);
    }
    // needle pointing at 82%
    let na = (45.0f32 + 270.0 * 0.82).to_radians();
    let (nx, ny) = (-na.sin(), na.cos());
    let along = dx * nx + dy * ny;
    let across = (dx * ny - dy * nx).abs();
    if along > -6.0 && along < 80.0 && across < 6.5 - along * 0.05 {
        c = [0.96, 0.97, 1.0];
    }
    if dist < 15.0 {
        c = if dist < 8.0 { [0.06, 0.07, 0.1] } else { [0.96, 0.97, 1.0] };
    }
    [c[0], c[1], c[2], 1.0]
}

fn render(size: u32) -> Vec<u8> {
    let ss = 4;
    let scale = 256.0 / size as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let mut acc = [0.0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let x = (px as f32 + (sx as f32 + 0.5) / ss as f32) * scale;
                    let y = (py as f32 + (sy as f32 + 0.5) / ss as f32) * scale;
                    let c = sample(x, y);
                    for k in 0..3 {
                        acc[k] += c[k] * c[3];
                    }
                    acc[3] += c[3];
                }
            }
            let n = (ss * ss) as f32;
            let a = acc[3] / n;
            let px_col = |k: usize| if acc[3] > 0.0 { (acc[k] / acc[3]).clamp(0.0, 1.0) } else { 0.0 };
            out.extend_from_slice(&[(px_col(0) * 255.0) as u8, (px_col(1) * 255.0) as u8, (px_col(2) * 255.0) as u8, (a * 255.0) as u8]);
        }
    }
    out
}

fn png(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().expect("png");
        w.write_image_data(rgba).expect("png");
    }
    buf
}

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
    let _ = std::fs::create_dir_all(&root);
    let sizes = [16u32, 24, 32, 48, 64, 128, 256];
    let images: Vec<(u32, Vec<u8>)> = sizes.iter().map(|&s| (s, png(s, &render(s)))).collect();
    std::fs::write(root.join("logo.png"), &images.last().expect("img").1).expect("write logo");
    // ICO: header, one directory entry per size, then the PNG data
    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0]);
    ico.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (s, data) in &images {
        let b = if *s >= 256 { 0 } else { *s as u8 };
        ico.extend_from_slice(&[b, b, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &images {
        ico.extend_from_slice(data);
    }
    std::fs::write(root.join("app.ico"), ico).expect("write ico");
    println!("icon: wrote assets/logo.png and assets/app.ico");
}
