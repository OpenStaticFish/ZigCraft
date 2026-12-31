use anyhow::{Result, ensure};
use image::RgbImage;
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Debug, Serialize)]
pub struct Difference {
    pub width: u32,
    pub height: u32,
    /// Errors in units of 1/255 after decoding the sRGB transfer function.
    pub mean: [f64; 3],
    pub maximum: [f64; 3],
    pub differing_pixels: u64,
    pub over_threshold: u64,
    pub passed: bool,
}

fn linear(v: u8) -> f64 {
    let s = f64::from(v) / 255.;
    if s <= 0.04045 {
        255. * s / 12.92
    } else {
        255. * ((s + 0.055) / 1.055).powf(2.4)
    }
}

pub fn mean_luminance(path: &Path) -> Result<f64> {
    Ok(luminance(&image::open(path)?.into_rgb8()))
}

pub fn seam_luminance(path: &Path, x: u32, rows: [u32; 2]) -> Result<[f64; 2]> {
    let image = image::open(path)?.into_rgb8();
    ensure!(
        image.dimensions() == (960, 540),
        "unexpected seam capture size"
    );
    Ok(rows
        .map(|y| luminance(&image::imageops::crop_imm(&image, x - 12, y - 12, 24, 24).to_image())))
}

fn luminance(image: &RgbImage) -> f64 {
    let lut: [f64; 256] = std::array::from_fn(|i| linear(i as u8) / 255.);
    let sum = image
        .pixels()
        .map(|p| {
            let [r, g, b] = p.0.map(|v| lut[v as usize]);
            0.2126 * r + 0.7152 * g + 0.0722 * b
        })
        .sum::<f64>();
    sum / (f64::from(image.width()) * f64::from(image.height()))
}

pub fn compare(expected: &Path, actual: &Path, difference: Option<&Path>) -> Result<Difference> {
    let a = image::open(expected)?.into_rgb8();
    let b = image::open(actual)?.into_rgb8();
    let (width, height) = a.dimensions();
    ensure!(
        b.dimensions() == (width, height),
        "image size mismatch {:?} against {:?}",
        a.dimensions(),
        b.dimensions()
    );
    let mut diff = difference.map(|_| RgbImage::new(width, height));
    let lut: [f64; 256] = std::array::from_fn(|i| linear(i as u8));
    let mut mean = [0.; 3];
    let mut maximum = [0_f64; 3];
    let mut differing_pixels = 0;
    let mut over_threshold = 0;
    for (index, (x, y)) in a.pixels().zip(b.pixels()).enumerate() {
        if x == y {
            continue;
        }
        differing_pixels += 1;
        let mut excessive = false;
        for c in 0..3 {
            let error = (lut[x[c] as usize] - lut[y[c] as usize]).abs();
            mean[c] += error;
            maximum[c] = maximum[c].max(error);
            excessive |= error > 3.;
            if let Some(display) = &mut diff {
                display.as_mut()[index * 3 + c] = (error * 10.).min(255.) as u8;
            }
        }
        over_threshold += u64::from(excessive);
    }
    if let (Some(image), Some(path)) = (diff, difference) {
        image.save(path)?;
    }
    let mean = mean.map(|s| s / (f64::from(width) * f64::from(height)));
    let passed = mean.iter().all(|&x| x <= 1.) && maximum.iter().all(|&x| x <= 3.);
    Ok(Difference {
        width,
        height,
        mean,
        maximum,
        differing_pixels,
        over_threshold,
        passed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slight_and_local_errors_are_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.png");
        let b = dir.path().join("b.png");
        let mut original = RgbImage::new(40, 40);
        original.save(&a).unwrap();
        original.put_pixel(1, 1, image::Rgb([0, 0, 255]));
        original.save(&b).unwrap();
        assert!(compare(&a, &a, None).unwrap().passed);
        let diff = compare(&a, &b, None).unwrap();
        assert_eq!(diff.differing_pixels, 1);
        assert_eq!(diff.over_threshold, 1);
        assert!(diff.mean[2] < 1.);
        assert!(!diff.passed);
    }
}
