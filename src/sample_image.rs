use axum::body::Bytes;
use axum::http::header;
use axum::response::IntoResponse;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, GrayImage, ImageEncoder, Luma};
use std::sync::OnceLock;

pub const WIDTH: u32 = 800;
pub const HEIGHT: u32 = 480;
/// TRMNL OG refuses an image larger than this.
pub const MAX_BYTES: usize = 90_000;

pub async fn get_sample_image() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "image/png")], sample_png().clone())
}

pub fn sample_png() -> &'static Bytes {
    static PNG: OnceLock<Bytes> = OnceLock::new();
    PNG.get_or_init(|| Bytes::from(render()))
}

fn render() -> Vec<u8> {
    let mut img = GrayImage::from_pixel(WIDTH, HEIGHT, Luma([255]));
    fill_rect(&mut img, 0, 0, WIDTH, 24, 0);
    fill_rect(&mut img, 0, HEIGHT - 24, WIDTH, 24, 0);
    fill_rect(&mut img, 0, 0, 24, HEIGHT, 0);
    fill_rect(&mut img, WIDTH - 24, 0, 24, HEIGHT, 0);
    draw_text(&mut img, "LOCAL", 14);

    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(img.as_raw(), WIDTH, HEIGHT, ExtendedColorType::L8)
        .expect("encode sample png");
    assert!(bytes.len() <= MAX_BYTES, "sample png is {} bytes", bytes.len());
    bytes
}

fn draw_text(img: &mut GrayImage, text: &str, scale: u32) {
    let gap = scale;
    let text_width = text.chars().count() as u32 * (5 * scale + gap) - gap;
    let text_height = 7 * scale;
    let mut x = (WIDTH - text_width) / 2;
    let y = (HEIGHT - text_height) / 2;
    for ch in text.chars() {
        draw_glyph(img, ch, x, y, scale);
        x += 5 * scale + gap;
    }
}

fn draw_glyph(img: &mut GrayImage, ch: char, origin_x: u32, origin_y: u32, scale: u32) {
    for (row, bits) in glyph(ch).into_iter().enumerate() {
        for (col, pixel) in bits.chars().enumerate() {
            if pixel != '#' {
                continue;
            }
            fill_rect(
                img,
                origin_x + col as u32 * scale,
                origin_y + row as u32 * scale,
                scale,
                scale,
                0,
            );
        }
    }
}

fn glyph(ch: char) -> [&'static str; 7] {
    match ch {
        'L' => ["#....", "#....", "#....", "#....", "#....", "#....", "#####"],
        'O' => [".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."],
        'C' => [".###.", "#...#", "#....", "#....", "#....", "#...#", ".###."],
        'A' => [".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"],
        _ => [".....", ".....", ".....", ".....", ".....", ".....", "....."],
    }
}

fn fill_rect(img: &mut GrayImage, x: u32, y: u32, width: u32, height: u32, value: u8) {
    for py in y..y + height {
        for px in x..x + width {
            img.put_pixel(px, py, Luma([value]));
        }
    }
}
