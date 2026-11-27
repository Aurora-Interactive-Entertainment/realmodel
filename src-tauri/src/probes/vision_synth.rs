use std::io::Write;

use base64::Engine;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use rand::seq::SliceRandom;
use rand::Rng;
use rand_chacha::ChaCha8Rng;

/// Synthesizes a crisp 240x240 RGBA PNG containing a 4x4 grid with randomized
/// crimson squares and cobalt circles. Zero external image library dependencies.
pub fn synthesize_grid_png(rng: &mut ChaCha8Rng) -> (String, usize, usize) {
    let size: usize = 240;
    let grid_n: usize = 4;
    let cell: usize = size / grid_n;

    let red_squares: usize = rng.gen_range(2..=5);
    let blue_circles: usize = rng.gen_range(2..=5);

    let mut slots: Vec<usize> = (0..(grid_n * grid_n)).collect();
    slots.shuffle(rng);

    // 0 = empty, 1 = crimson square, 2 = cobalt circle
    let mut board = vec![0u8; grid_n * grid_n];
    for &idx in slots.iter().take(red_squares) {
        board[idx] = 1;
    }
    for &idx in slots.iter().skip(red_squares).take(blue_circles) {
        board[idx] = 2;
    }

    let mut raw = Vec::with_capacity(size * (size * 4 + 1));
    for y in 0..size {
        raw.push(0u8); // PNG filter None
        let gy = (y / cell).min(grid_n - 1);
        let ly = (y % cell) as i32;
        for x in 0..size {
            let gx = (x / cell).min(grid_n - 1);
            let lx = (x % cell) as i32;

            // Light grid border
            let is_border = lx == 0 || ly == 0 || x == size - 1 || y == size - 1;
            if is_border {
                raw.extend_from_slice(&[215, 220, 230, 255]);
                continue;
            }

            let kind = board[gy * grid_n + gx];
            let center = (cell / 2) as i32;
            let dx = lx - center;
            let dy = ly - center;

            match kind {
                1 => {
                    // Solid crimson square (margin 12px)
                    if dx.abs() <= 17 && dy.abs() <= 17 {
                        raw.extend_from_slice(&[220, 38, 38, 255]);
                    } else {
                        raw.extend_from_slice(&[250, 251, 253, 255]);
                    }
                }
                2 => {
                    // Solid cobalt circle (radius 18px)
                    if dx * dx + dy * dy <= 18 * 18 {
                        raw.extend_from_slice(&[37, 99, 235, 255]);
                    } else {
                        raw.extend_from_slice(&[250, 251, 253, 255]);
                    }
                }
                _ => {
                    raw.extend_from_slice(&[250, 251, 253, 255]);
                }
            }
        }
    }

    let png_bytes = encode_rgba_png(size as u32, size as u32, &raw);
    let b64 = base64::engine::general_purpose::STANDARD.encode(png_bytes);
    (b64, red_squares, blue_circles)
}

fn encode_rgba_png(width: u32, height: u32, raw_scanlines: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    write_png_chunk(&mut out, b"IHDR", &ihdr);

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    let _ = encoder.write_all(raw_scanlines);
    let idat = encoder.finish().unwrap_or_default();
    write_png_chunk(&mut out, b"IDAT", &idat);

    write_png_chunk(&mut out, b"IEND", &[]);
    out
}

fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(tag);
    hasher.update(data);
    let crc = hasher.finalize();
    out.extend_from_slice(&crc.to_be_bytes());
}
