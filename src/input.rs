//! Load input files (PDF / image) into RGB images for OCR.
//!
//! Policy mirrors `docmore.minicpm_ocr.input`: PDF DPI/min-short-side and
//! page ranges, standalone images upscaled so their short side reaches
//! `MIN_IMAGE_DIM`, and content-based PDF detection (`%PDF-` magic; the
//! optional Magika detector is replaced by the magic check).

use std::io::Cursor;
use std::path::Path;

use image::{ImageFormat, ImageReader, RgbImage};

use crate::error::{Error, Result};
use crate::pdf;
use crate::settings::settings;

/// Number of leading bytes inspected for content detection.
const SNIFF_BYTES: usize = 64 * 1024;

/// Load a raster image, upscaling so its short side meets `min_image_dim`.
pub fn load_image(filepath: &str, min_image_dim: u32) -> Result<RgbImage> {
    let data = std::fs::read(filepath)?;
    load_image_bytes(&data, min_image_dim)
}

/// Load a raster image from raw bytes (same policy as [`load_image`]).
pub fn load_image_bytes(data: &[u8], min_image_dim: u32) -> Result<RgbImage> {
    let image = decode_rgb(data)?;
    if image.width() < min_image_dim || image.height() < min_image_dim {
        let scale = min_image_dim as f64 / image.width().min(image.height()) as f64;
        let new_size = (
            (image.width() as f64 * scale) as u32,
            (image.height() as f64 * scale) as u32,
        );
        return Ok(image::imageops::resize(
            &image,
            new_size.0.max(1),
            new_size.1.max(1),
            image::imageops::FilterType::Lanczos3,
        ));
    }
    Ok(image)
}

/// Decode arbitrary image bytes to RGB, normalising every failure.
pub fn decode_rgb(data: &[u8]) -> Result<RgbImage> {
    let reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|err| Error::value(format!("cannot decode image: {err}")))?;
    let image = reader
        .decode()
        .map_err(|err| Error::value(format!("cannot decode image: {err}")))?;
    Ok(image.to_rgb8())
}

/// Render selected PDF pages to RGB images (`page_range` is 1-based).
pub fn load_pdf_images(
    filepath: &str,
    page_range: Option<&[usize]>,
    image_dpi: i64,
    min_pdf_image_dim: u32,
) -> Result<Vec<RgbImage>> {
    let data = std::fs::read(filepath)?;
    load_pdf_bytes(&data, page_range, image_dpi, min_pdf_image_dim)
}

/// Render selected PDF pages from raw bytes (same policy as
/// [`load_pdf_images`]).
pub fn load_pdf_bytes(
    data: &[u8],
    page_range: Option<&[usize]>,
    image_dpi: i64,
    min_pdf_image_dim: u32,
) -> Result<Vec<RgbImage>> {
    let pages: Option<Vec<usize>> = page_range.map(|range| {
        range
            .iter()
            .filter_map(|page| page.checked_sub(1))
            .collect()
    });
    pdf::pdf_to_images(data, image_dpi, pages.as_deref(), Some(min_pdf_image_dim))
}

/// Python `int()` on a page-range component: whitespace is allowed, and
/// underscores may separate digits. Error text matches CPython's ValueError.
fn python_int(text: &str) -> Result<i64> {
    let invalid = || {
        Error::value(format!(
            "invalid literal for int() with base 10: {}",
            crate::pyutil::repr_str(text)
        ))
    };
    let trimmed = text.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    let mut cleaned = String::with_capacity(trimmed.len());
    for (index, ch) in chars.iter().enumerate() {
        if *ch == '_' {
            let has_digit_before = index > 0 && chars[index - 1].is_ascii_digit();
            let has_digit_after = index + 1 < chars.len() && chars[index + 1].is_ascii_digit();
            if !has_digit_before || !has_digit_after {
                return Err(invalid());
            }
            continue;
        }
        cleaned.push(*ch);
    }
    cleaned.parse::<i64>().map_err(|_| invalid())
}

/// Parse a 1-based page-range string like `"1-5,7,9-12"` into deduplicated,
/// ascending page numbers.
///
/// Mirrors CPython exactly: every comma component must parse, a component
/// with more than one `-` raises the tuple-unpack error, and a reversed range
/// (`4-2`) is empty.
pub fn parse_range_str(range_str: &str) -> Result<Vec<usize>> {
    let mut page_lst: Vec<usize> = Vec::new();
    for part in range_str.split(',') {
        let pieces: Vec<&str> = part.split('-').collect();
        match pieces.as_slice() {
            [single] => {
                let page = python_int(single)?;
                page_lst.push(page as usize);
            }
            [start, end] => {
                let start = python_int(start)?;
                let end = python_int(end)?;
                // Python `range(start, end + 1)` yields nothing when reversed.
                if end >= start {
                    for page in start..=end {
                        page_lst.push(page as usize);
                    }
                }
            }
            _ => return Err(Error::value("too many values to unpack (expected 2)")),
        }
    }
    page_lst.sort_unstable();
    page_lst.dedup();
    Ok(page_lst)
}

/// Decide whether `data` is a PDF by content (magic bytes).
pub fn sniff_is_pdf(data: &[u8]) -> bool {
    let prefix = &data[..data.len().min(SNIFF_BYTES)];
    prefix.starts_with(b"%PDF-")
}

/// Load PDF or image bytes into a list of RGB images (one per page).
///
/// `page_range` may carry a 1-based range string like `"1-5,7"`; content type
/// is detected from the bytes themselves.
pub fn load_bytes(data: &[u8], page_range: Option<&str>) -> Result<Vec<RgbImage>> {
    let parsed_range = match page_range {
        Some(value) if !value.is_empty() => Some(parse_range_str(value)?),
        _ => None,
    };
    if sniff_is_pdf(data) {
        let current = settings();
        load_pdf_bytes(
            data,
            parsed_range.as_deref(),
            current.image_dpi,
            current.min_pdf_image_dim,
        )
    } else {
        Ok(vec![load_image_bytes(data, settings().min_image_dim)?])
    }
}

/// Load a PDF or image file into a list of RGB images (one per page).
pub fn load_file(filepath: &str, page_range: Option<&str>) -> Result<Vec<RgbImage>> {
    let data = std::fs::read(filepath)?;
    load_bytes(&data, page_range)
}

/// Save an RGB image as PNG (asset crops use `.png` paths).
pub fn save_png(image: &RgbImage, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    image
        .save_with_format(path, ImageFormat::Png)
        .map_err(|err| Error::io(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_ranges() {
        assert_eq!(parse_range_str("1-3,5").unwrap(), vec![1, 2, 3, 5]);
        assert_eq!(parse_range_str("5,1,1").unwrap(), vec![1, 5]);
        assert_eq!(parse_range_str("4-2").unwrap(), Vec::<usize>::new());
        assert_eq!(parse_range_str(" 1 - 3 ").unwrap(), vec![1, 2, 3]);
        assert_eq!(parse_range_str("0").unwrap(), vec![0]);
        assert!(parse_range_str("x").is_err());
        assert!(parse_range_str("1,,2").is_err());
        assert!(parse_range_str("1-2-3").is_err());
        assert!(parse_range_str("1-").is_err());
        assert_eq!(
            parse_range_str("1,,2").unwrap_err().to_string(),
            "invalid literal for int() with base 10: ''"
        );
    }

    #[test]
    fn pdf_sniff() {
        assert!(sniff_is_pdf(b"%PDF-1.7\n..."));
        assert!(!sniff_is_pdf(b"\x89PNG\r\n"));
    }
}
