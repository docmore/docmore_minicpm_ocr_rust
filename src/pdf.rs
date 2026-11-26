//! PDF rasterization with the pure-Rust `hayro` renderer.
//!
//! Mirrors `docmore_utility.pdf_to_images` policy: DPI zoom, a minimum
//! short-side pixel size, white page background, selected pages, and RGB
//! output. Pixel-identical output with PyMuPDF is not claimed (ADR-003).

use hayro::hayro_interpret::{InterpreterSettings, TransformExt};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings, render_into};
use image::RgbImage;

use crate::error::{Error, Result};

/// Render selected PDF pages (0-based page indices) to RGB images.
pub fn pdf_to_images(
    data: &[u8],
    dpi: i64,
    pages: Option<&[usize]>,
    min_dim: Option<u32>,
) -> Result<Vec<RgbImage>> {
    if dpi <= 0 {
        return Err(Error::value(format!("dpi 必须为正数，当前: {dpi}")));
    }
    if matches!(min_dim, Some(value) if value == 0) {
        return Err(Error::value(format!(
            "min_dim 必须为正数，当前: {}",
            min_dim.unwrap_or(0)
        )));
    }
    let pdf = Pdf::new(data.to_vec())
        .map_err(|err| Error::value(format!("PDF 已加密，无法渲染: 内存数据 ({err:?})")))?;
    let all_pages = pdf.pages();
    let page_indices: Vec<usize> = match pages {
        None => (0..all_pages.len()).collect(),
        Some(list) => {
            let mut sorted: Vec<usize> = list.to_vec();
            sorted.sort_unstable();
            sorted.dedup();
            sorted
        }
    };
    for &idx in &page_indices {
        if idx >= all_pages.len() {
            return Err(Error::value(format!(
                "页索引 {idx} 越界（共 {} 页）",
                all_pages.len()
            )));
        }
    }

    let cache = RenderCache::new();
    let interpreter = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    let zoom = dpi as f64 / 72.0;
    let mut results = Vec::with_capacity(page_indices.len());
    for idx in page_indices {
        let page = &all_pages[idx];
        let (base_w, base_h) = page.render_dimensions();
        let short_side = base_w.min(base_h);
        let mut page_zoom = zoom;
        if let Some(min_dim) = min_dim
            && (short_side as f64) * page_zoom < min_dim as f64
        {
            page_zoom = min_dim as f64 / short_side as f64;
        }
        let width = ((base_w as f64) * page_zoom).ceil() as u16;
        let height = ((base_h as f64) * page_zoom).ceil() as u16;
        let width = width.max(1);
        let height = height.max(1);
        let mut ctx = RenderContext::new(width, height);
        let transform = Affine::scale_non_uniform(page_zoom, page_zoom)
            * page.initial_transform(true).to_kurbo();
        render_into(
            page,
            &cache,
            &interpreter,
            &render_settings,
            &mut ctx,
            transform,
        );
        ctx.flush();
        let mut pixmap = Pixmap::new(ctx.width(), ctx.height());
        let mut resources = Resources::default();
        ctx.render_with(
            &mut pixmap,
            &mut resources,
            RasterizerSettings {
                target_init: TargetInit::Clear(WHITE),
                ..Default::default()
            },
        );
        let rgba = pixmap.take_rgba8(hayro::vello_cpu::peniko::ImageAlphaType::Alpha);
        let mut rgb = RgbImage::new(width as u32, height as u32);
        for (pixel, out) in rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(rgb.as_mut().as_chunks_mut::<3>().0)
        {
            out.copy_from_slice(&pixel[..3]);
        }
        results.push(rgb);
    }
    Ok(results)
}

/// Page count without rendering (used for validation/messages).
pub fn page_count(data: &[u8]) -> Result<usize> {
    Pdf::new(data.to_vec())
        .map(|pdf| pdf.pages().len())
        .map_err(|err| Error::value(format!("PDF 已加密，无法渲染: 内存数据 ({err:?})")))
}
