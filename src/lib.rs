//! `docmore_minicpm_ocr` — MiniCPM-OCR document conversion in Rust.
//!
//! Two-stage pipeline: PP-DocLayoutV3 ONNX layout detection, then per-region
//! recognition through an OpenAI-compatible MiniCPM-OCR endpoint. Produces
//! Markdown, HTML, structured JSON and (optionally) a DoclingDocument, with a
//! CLI and a FastAPI-compatible HTTP service.

pub mod api;
pub mod cli;
pub mod docling;
pub mod error;
pub mod fsutil;
pub mod geometry;
pub mod input;
pub mod jsonfmt;
pub mod layout;
pub mod mode;
pub mod model;
pub mod pdf;
pub mod postprocess;
pub mod prompts;
pub mod pyutil;
pub mod schema;
pub mod server;
pub mod settings;
pub mod table;

pub use api::{convert, get_supported_files, save_merged_output};
pub use docling::to_docling_document;
pub use error::{Error, ErrorKind, Result};
pub use model::InferenceManager;
pub use schema::{BatchInputItem, BatchOutputItem, GenerationResult, LayoutBox};

/// Package version (mirrors the Python `__version__`).
#[expect(
    non_upper_case_globals,
    reason = "matches the Python package's __version__ name"
)]
pub const __version__: &str = "0.3.0";
