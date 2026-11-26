//! Core data types shared by the pipeline, HTTP server and Docling export.

use image::RgbImage;
use indexmap::IndexMap;

/// A detected layout element (PP-DocLayoutV3 output).
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutBox {
    pub cls_id: i32,
    pub label: String,
    pub score: f64,
    pub coordinate: [i32; 4],
    pub order: Option<i32>,
    pub polygon_points: Option<Vec<[f64; 2]>>,
}

impl LayoutBox {
    pub fn new(
        cls_id: i32,
        label: impl Into<String>,
        score: f64,
        coordinate: [i32; 4],
        order: Option<i32>,
    ) -> Self {
        Self {
            cls_id,
            label: label.into(),
            score,
            coordinate,
            order,
            polygon_points: None,
        }
    }

    /// Polygon points or the four rectangle corners (Python `to_dict`).
    pub fn polygon_or_rect(&self) -> Vec<[f64; 2]> {
        if let Some(points) = &self.polygon_points {
            return points.clone();
        }
        let [x1, y1, x2, y2] = self.coordinate;
        vec![
            [x1 as f64, y1 as f64],
            [x2 as f64, y1 as f64],
            [x2 as f64, y2 as f64],
            [x1 as f64, y2 as f64],
        ]
    }
}

/// A single cell decoded from an OTSL table stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableCell {
    pub text: String,
    pub row_span: usize,
    pub col_span: usize,
    pub start_row: usize,
    pub end_row: usize,
    pub start_col: usize,
    pub end_col: usize,
}

/// Raw completion result from the VLM endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationResult {
    pub raw: String,
    pub token_count: u64,
    pub error: bool,
}

impl GenerationResult {
    pub fn ok(raw: String, token_count: u64) -> Self {
        Self {
            raw,
            token_count,
            error: false,
        }
    }

    pub fn failed() -> Self {
        Self {
            raw: String::new(),
            token_count: 0,
            error: true,
        }
    }
}

/// One page to process: an RGB image plus optional per-page overrides.
#[derive(Debug, Clone)]
pub struct BatchInputItem {
    pub image: RgbImage,
    pub prompt: Option<String>,
    pub prompt_type: Option<String>,
    pub page_index: Option<usize>,
    pub include_headers_footers: Option<bool>,
}

impl BatchInputItem {
    pub fn new(image: RgbImage) -> Self {
        Self {
            image,
            prompt: None,
            prompt_type: None,
            page_index: None,
            include_headers_footers: None,
        }
    }
}

/// One assembled block: label + pixel bbox + content (+ asset key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub label: String,
    pub bbox: [i32; 4],
    pub content: String,
    pub asset: Option<String>,
}

/// One page of engine output.
#[derive(Debug, Clone)]
pub struct BatchOutputItem {
    pub markdown: String,
    pub html: String,
    pub chunks: Vec<Chunk>,
    pub raw: String,
    pub page_box: [i32; 4],
    pub token_count: u64,
    pub images: IndexMap<String, RgbImage>,
    pub error: bool,
}

impl BatchOutputItem {
    pub fn empty() -> Self {
        Self {
            markdown: String::new(),
            html: String::new(),
            chunks: Vec::new(),
            raw: String::new(),
            page_box: [0, 0, 0, 0],
            token_count: 0,
            images: IndexMap::new(),
            error: false,
        }
    }
}
