//! Saves an egui screenshot as a PNG (used by `--screenshot`).
#![forbid(unsafe_code)]

use std::fs::File;
use std::io::{self, BufWriter};
use std::path::Path;

pub fn save_png(path: &Path, image: &egui::ColorImage) -> io::Result<()> {
    let [width, height] = image.resolution();
    let mut encoder = png::Encoder::new(
        BufWriter::new(File::create(path)?),
        width as u32,
        height as u32,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(io::Error::other)?;
    let bytes: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
    writer.write_image_data(&bytes).map_err(io::Error::other)
}

#[cfg(test)]
mod tests;
