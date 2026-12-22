use std::path::Path;

use bincode::{Decode, Encode};
use image::imageops::FilterType;
use kmeans_colors::get_kmeans_hamerly;
use mtk::{Color, rgb};
use palette::{FromColor, IntoColor, Lab, Srgb};

#[derive(Debug, Clone, Copy, PartialEq, Encode, Decode)]
pub struct Swatch {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub percentage: f32,
}

impl Swatch {
    pub fn to_color(self) -> Color {
        rgb!(self.r, self.g, self.b)
    }

    /// How well this swatch stands for its cover: the more of it there is, and
    /// the more vivid it is, the better. A gray still wins when it is nearly
    /// all there is, so that a small detail does not color a gray cover.
    fn presence(&self) -> f32 {
        /// What a gray is worth next to a vivid color covering as much.
        const GRAY: f32 = 0.15;
        /// The OKLCH chroma from which a color is as vivid as it needs to be.
        const VIVID: f32 = 0.12;
        let (_, chroma, _, _) = self.to_color().to_oklch();
        self.percentage * (GRAY + (chroma / VIVID).min(1.0))
    }
}

/// The color that stands for a cover, out of its palette. The most common one
/// is often the white or the black around the picture.
pub fn accent(palette: &[Swatch]) -> Option<Color> {
    palette
        .iter()
        .max_by(|a, b| a.presence().total_cmp(&b.presence()))
        .map(|s| s.to_color())
}

pub fn extract_album_palette<P: AsRef<Path>>(
    path: P,
    k: usize,
) -> Result<Vec<Swatch>, Box<dyn std::error::Error>> {
    let img = image::open(path)?;

    let thumb = img.resize(256, 256, FilterType::Triangle).to_rgb8();

    let lab_pixels: Vec<Lab> = thumb
        .pixels()
        .map(|p| {
            let srgb = Srgb::new(
                p[0] as f32 / 255.0,
                p[1] as f32 / 255.0,
                p[2] as f32 / 255.0,
            );
            srgb.into_color()
        })
        .collect();

    let max_iterations = 20;
    let converge = 1.0;
    let verbose = false;
    let seed = 42;

    let result = get_kmeans_hamerly(k, max_iterations, converge, verbose, &lab_pixels, seed);

    let mut counts = vec![0usize; k];
    for &idx in &result.indices {
        counts[idx as usize] += 1;
    }

    let total_pixels = lab_pixels.len() as f32;

    let mut palette: Vec<Swatch> = result
        .centroids
        .into_iter()
        .enumerate()
        .map(|(i, lab)| {
            let srgb: Srgb = Srgb::from_color(lab);
            Swatch {
                r: (srgb.red.clamp(0.0, 1.0) * 255.0).round() as u8,
                g: (srgb.green.clamp(0.0, 1.0) * 255.0).round() as u8,
                b: (srgb.blue.clamp(0.0, 1.0) * 255.0).round() as u8,
                percentage: (counts[i] as f32 / total_pixels) * 100.0,
            }
        })
        .collect();

    palette.sort_by(|a, b| b.percentage.partial_cmp(&a.percentage).unwrap());
    Ok(palette)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accent_of(palette: &[(u8, u8, u8, f32)]) -> (u8, u8, u8) {
        let palette: Vec<Swatch> = palette
            .iter()
            .map(|&(r, g, b, percentage)| Swatch {
                r,
                g,
                b,
                percentage,
            })
            .collect();
        let color = accent(&palette).unwrap();
        let picked = palette.iter().find(|s| s.to_color() == color).unwrap();
        (picked.r, picked.g, picked.b)
    }

    #[test]
    fn the_accent_is_the_picture_not_what_is_around_it() {
        // A blue disc, split in several blues, on white.
        let disc = [
            (254, 254, 254, 33.0),
            (20, 32, 180, 28.0),
            (14, 24, 150, 22.0),
            (40, 70, 215, 16.0),
            (180, 170, 110, 1.0),
        ];
        assert_eq!(accent_of(&disc), (20, 32, 180));
        // A red title on black.
        assert_eq!(
            accent_of(&[(4, 4, 4, 78.0), (225, 20, 35, 22.0)]),
            (225, 20, 35)
        );
        // A speck of red on a gray photo leaves it gray.
        assert_eq!(
            accent_of(&[(90, 90, 92, 60.0), (20, 20, 20, 37.0), (225, 20, 35, 3.0)]),
            (90, 90, 92)
        );
        assert_eq!(accent(&[]), None);
    }
}
