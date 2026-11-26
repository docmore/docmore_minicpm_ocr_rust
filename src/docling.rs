//! DoclingDocument export (docling-core 1.12.0 compatible).
//!
//! `BatchOutputItem.chunks` carry structured layout blocks (label, pixel bbox,
//! content). This module converts one output per page into a single
//! `DoclingDocument`, then writes the JSON and Markdown forms the Python
//! package produces through `docling_core.types.doc.DoclingDocument.save_as_*`.
//!
//! Serialization is reproduced field by field (including the omission of null
//! optionals and the referenced-image artifact naming), so downstream Docling
//! consumers see the same document. Image *bytes* are produced by the Rust
//! image encoder and therefore need not be byte-identical to Pillow's PNGs;
//! file names, sizes, hashes and layout are identical.

use std::path::{Path, PathBuf};

use image::RgbImage;
use indexmap::IndexMap;
use scraper::{Html, Selector};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::fsutil::write_text;
use crate::input::save_png;
use crate::schema::BatchOutputItem;

/// docling-core version whose on-disk schema is reproduced.
pub const DOCLING_VERSION: &str = "1.12.0";

const PICTURE_LABELS: [&str; 3] = ["image", "header_image", "footer_image"];

fn text_label(label: &str) -> &'static str {
    match label {
        "vision_footnote" | "footnote" => "footnote",
        "header" => "page_header",
        "footer" => "page_footer",
        "algorithm" | "code" => "code",
        "formula" | "display_formula" | "inline_formula" => "formula",
        "text" | "vertical_text" | "content" | "abstract" | "aside_text" | "reference_content"
        | "reference" | "seal" | "formula_number" => "text",
        _ => "text",
    }
}

#[derive(Clone, Copy)]
struct Prov {
    page_no: u32,
    bbox: [f64; 4],
}

#[derive(Clone)]
struct DocCell {
    row_span: usize,
    col_span: usize,
    start_row: usize,
    end_row: usize,
    start_col: usize,
    end_col: usize,
    text: String,
    column_header: bool,
}

struct TablePayload {
    cells: Vec<DocCell>,
    num_rows: usize,
    num_cols: usize,
}

enum ItemKind {
    Text {
        label: &'static str,
        text: String,
        level: Option<usize>,
    },
    Picture {
        alt: String,
        image: Option<RgbImage>,
    },
    Table(TablePayload),
}

struct DocItem {
    prov: Prov,
    kind: ItemKind,
}

/// In-memory DoclingDocument (body-level items plus pages).
pub struct DoclingDocument {
    name: String,
    items: Vec<DocItem>,
    pages: IndexMap<u32, [f64; 2]>,
}

fn parse_document(content: &str) -> Html {
    Html::parse_document(content)
}

fn select_first<'a>(html: &'a Html, pattern: &str) -> Option<scraper::ElementRef<'a>> {
    let selector = Selector::parse(pattern).ok()?;
    html.select(&selector).next()
}

/// `BeautifulSoup(...).get_text(separator=" ", strip=True)`.
fn block_text(content: &str) -> String {
    let html = parse_document(content);
    let root = html.root_element();
    let mut parts: Vec<&str> = Vec::new();
    for node in root.descendants() {
        if let Some(text) = node.value().as_text() {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed);
            }
        }
    }
    parts.join(" ")
}

fn picture_alt(content: &str) -> String {
    let html = parse_document(content);
    match select_first(&html, "img") {
        Some(img) => img.attr("alt").unwrap_or("").to_string(),
        None => String::new(),
    }
}

fn parse_span(value: Option<&str>) -> Result<usize> {
    match value {
        None => Ok(1),
        Some(raw) => {
            let raw = raw.trim();
            if raw.is_empty() {
                return Ok(1);
            }
            raw.parse::<i64>()
                .map(|value| value.max(0) as usize)
                .map_err(|_| Error::value(format!("invalid table span: {raw:?}")))
        }
    }
}

/// Parse an HTML `<table>` into docling `TableData` cells (same span walk as
/// the Python bridge).
fn parse_html_table(content: &str) -> Result<TablePayload> {
    let html = parse_document(content);
    let Some(table) = select_first(&html, "table") else {
        return Ok(TablePayload {
            cells: Vec::new(),
            num_rows: 0,
            num_cols: 0,
        });
    };
    let Ok(row_selector) = Selector::parse("tr") else {
        return Ok(TablePayload {
            cells: Vec::new(),
            num_rows: 0,
            num_cols: 0,
        });
    };
    let Ok(cell_selector) = Selector::parse("td, th") else {
        return Ok(TablePayload {
            cells: Vec::new(),
            num_rows: 0,
            num_cols: 0,
        });
    };

    let rows: Vec<_> = table.select(&row_selector).collect();
    let mut cells: Vec<DocCell> = Vec::new();
    let num_rows = rows.len();
    let mut num_cols = 0usize;
    for (row_index, row) in rows.iter().enumerate() {
        let mut col = 0usize;
        for cell in row.select(&cell_selector) {
            while cells.iter().any(|existing| {
                existing.start_row <= row_index
                    && row_index < existing.end_row
                    && existing.start_col <= col
                    && col < existing.end_col
            }) {
                col += 1;
            }
            let row_span = parse_span(cell.attr("rowspan"))?;
            let col_span = parse_span(cell.attr("colspan"))?;
            let tag = cell.value().name();
            let column_header = tag.eq_ignore_ascii_case("th");
            let mut parts: Vec<&str> = Vec::new();
            for node in cell.descendants() {
                if let Some(text) = node.value().as_text() {
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        parts.push(trimmed);
                    }
                }
            }
            cells.push(DocCell {
                row_span,
                col_span,
                start_row: row_index,
                end_row: row_index + row_span,
                start_col: col,
                end_col: col + col_span,
                text: parts.join(" "),
                column_header,
            });
            col += col_span;
            num_cols = num_cols.max(col);
        }
    }
    Ok(TablePayload {
        cells,
        num_rows,
        num_cols,
    })
}

fn grid(payload: &TablePayload) -> Vec<Vec<DocCell>> {
    let mut rows: Vec<Vec<DocCell>> = (0..payload.num_rows)
        .map(|row| {
            (0..payload.num_cols)
                .map(|col| DocCell {
                    row_span: 1,
                    col_span: 1,
                    start_row: row,
                    end_row: row + 1,
                    start_col: col,
                    end_col: col + 1,
                    text: String::new(),
                    column_header: false,
                })
                .collect()
        })
        .collect();
    for cell in &payload.cells {
        let row_start = cell.start_row.min(payload.num_rows);
        let row_end = cell.end_row.min(payload.num_rows);
        let col_start = cell.start_col.min(payload.num_cols);
        let col_end = cell.end_col.min(payload.num_cols);
        for row in &mut rows[row_start..row_end] {
            for slot in &mut row[col_start..col_end] {
                *slot = cell.clone();
            }
        }
    }
    rows
}

/// Convert page outputs into one document, in page order.
pub fn to_docling_document(
    outputs: &[BatchOutputItem],
    name: &str,
    include_images: bool,
) -> Result<DoclingDocument> {
    let mut document = DoclingDocument {
        name: name.to_string(),
        items: Vec::new(),
        pages: IndexMap::new(),
    };

    for (page_index, output) in outputs.iter().enumerate() {
        let page_no = page_index as u32 + 1;
        let width = output.page_box[2] as f64;
        let height = output.page_box[3] as f64;
        document.pages.insert(page_no, [width, height]);

        for chunk in &output.chunks {
            let label = chunk.label.as_str();
            let bbox = [
                chunk.bbox[0] as f64,
                chunk.bbox[1] as f64,
                chunk.bbox[2] as f64,
                chunk.bbox[3] as f64,
            ];
            let prov = Prov { page_no, bbox };
            let content = chunk.content.as_str();

            if PICTURE_LABELS.contains(&label) {
                let alt = picture_alt(content);
                let image = if include_images && !output.images.is_empty() {
                    picture_for_chunk(output, chunk)
                } else {
                    None
                };
                document.items.push(DocItem {
                    prov,
                    kind: ItemKind::Picture { alt, image },
                });
                continue;
            }

            if content.is_empty() {
                continue;
            }

            if matches!(label, "table" | "Table" | "chart") && content.contains("<table") {
                let payload = parse_html_table(content)?;
                document.items.push(DocItem {
                    prov,
                    kind: ItemKind::Table(payload),
                });
                continue;
            }

            if matches!(label, "doc_title" | "paragraph_title" | "figure_title") {
                let text = block_text(content);
                if !text.is_empty() {
                    let level = if label == "doc_title" { 1 } else { 2 };
                    document.items.push(DocItem {
                        prov,
                        kind: ItemKind::Text {
                            label: "section_header",
                            text,
                            level: Some(level),
                        },
                    });
                }
                continue;
            }

            let text = block_text(content);
            if text.is_empty() {
                continue;
            }
            document.items.push(DocItem {
                prov,
                kind: ItemKind::Text {
                    label: text_label(label),
                    text,
                    level: None,
                },
            });
        }
    }

    Ok(document)
}

fn picture_for_chunk(output: &BatchOutputItem, chunk: &crate::schema::Chunk) -> Option<RgbImage> {
    if let Some(key) = chunk.asset.as_ref()
        && !key.is_empty()
        && let Some(image) = output.images.get(key)
    {
        return Some(image.clone());
    }
    let width = (chunk.bbox[2] - chunk.bbox[0]).max(1) as u32;
    let height = (chunk.bbox[3] - chunk.bbox[1]).max(1) as u32;
    output
        .images
        .values()
        .find(|image| image.width() == width && image.height() == height)
        .cloned()
}

// ---------------------------------------------------------------------------
// Markdown
// ---------------------------------------------------------------------------

/// `html.escape(text, quote=False)`.
fn html_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// `MarkdownDocSerializer._escape_underscores`.
fn escape_underscores(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut previous = '\0';
    for ch in text.chars() {
        if ch == '_' && previous != '\\' {
            out.push('\\');
        }
        out.push(ch);
        previous = ch;
    }
    out
}

fn markdown_text(text: &str) -> String {
    html_escape(&escape_underscores(text))
}

fn md_line_breaks(text: &str) -> String {
    text.split("\n\n")
        .map(|paragraph| paragraph.replace('\n', "  \n"))
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn longest_backtick_run(text: &str) -> usize {
    let mut longest = 0usize;
    let mut current = 0usize;
    for ch in text.chars() {
        if ch == '`' {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest
}

fn code_block(text: &str) -> String {
    let fence = "`".repeat(3.max(longest_backtick_run(text) + 1));
    format!("{fence}\n{text}\n{fence}")
}

fn flatten_header_rows(header_rows: &[Vec<String>], num_cols: usize) -> Vec<String> {
    if header_rows.is_empty() {
        return vec![String::new(); num_cols];
    }
    let mut flattened = Vec::with_capacity(num_cols);
    for col in 0..num_cols {
        let mut parts: Vec<&str> = Vec::new();
        for row in header_rows {
            let text = row.get(col).map(String::as_str).unwrap_or("");
            if !text.is_empty() && parts.last().copied() != Some(text) {
                parts.push(text);
            }
        }
        flattened.push(parts.join(" - "));
    }
    flattened
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ColType {
    None,
    Bool,
    Int,
    Float,
    Str,
}

fn is_python_int(text: &str) -> bool {
    let trimmed = text.trim();
    let trimmed = trimmed
        .strip_prefix('+')
        .or_else(|| trimmed.strip_prefix('-'))
        .unwrap_or(trimmed);
    if trimmed.is_empty() {
        return false;
    }
    let bytes = trimmed.as_bytes();
    if !bytes[0].is_ascii_digit() {
        return false;
    }
    let mut previous_digit = true;
    for &byte in &bytes[1..] {
        if byte == b'_' {
            if !previous_digit {
                return false;
            }
            previous_digit = false;
        } else if byte.is_ascii_digit() {
            previous_digit = true;
        } else {
            return false;
        }
    }
    previous_digit
}

fn is_python_float(text: &str) -> bool {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "inf" | "+inf" | "-inf" | "infinity" | "+infinity" | "-infinity" | "nan" | "+nan" | "-nan"
    ) {
        return true;
    }
    let unsigned = trimmed
        .strip_prefix('+')
        .or_else(|| trimmed.strip_prefix('-'))
        .unwrap_or(trimmed);
    if unsigned.is_empty() {
        return false;
    }
    let mut digit_seen = false;
    let mut dot_seen = false;
    let mut exponent_seen = false;
    let mut exponent_digits = false;
    let mut previous_underscore = false;
    let bytes = unsigned.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'0'..=b'9' => {
                digit_seen = true;
                if exponent_seen {
                    exponent_digits = true;
                }
                previous_underscore = false;
            }
            b'.' if !dot_seen && !exponent_seen => {
                dot_seen = true;
                previous_underscore = false;
            }
            b'e' | b'E' if digit_seen && !exponent_seen => {
                exponent_seen = true;
                previous_underscore = false;
                if index + 1 < bytes.len() && (bytes[index + 1] == b'+' || bytes[index + 1] == b'-')
                {
                    index += 1;
                }
                if index + 1 >= bytes.len() {
                    return false;
                }
            }
            b'_' if digit_seen && !previous_underscore => {
                previous_underscore = true;
            }
            _ => return false,
        }
        index += 1;
    }
    digit_seen && (!exponent_seen || exponent_digits) && !previous_underscore
}

fn is_thousands_number(text: &str) -> bool {
    let trimmed = text.trim();
    let unsigned = trimmed
        .strip_prefix('+')
        .or_else(|| trimmed.strip_prefix('-'))
        .unwrap_or(trimmed);
    let (integer, fraction) = match unsigned.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (unsigned, None),
    };
    let (first, groups) = match integer.split_once(',') {
        Some((first, rest)) => (first, rest.split(',').collect::<Vec<_>>()),
        None => return false,
    };
    if first.is_empty() || first.len() > 3 || !first.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if groups.is_empty()
        || groups
            .iter()
            .any(|group| group.len() != 3 || !group.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    match fraction {
        Some(fraction) => fraction.is_empty() || fraction.bytes().all(|b| b.is_ascii_digit()),
        None => true,
    }
}

fn column_type(values: &[String]) -> ColType {
    let mut result = ColType::Bool;
    for value in values {
        let kind = if value.is_empty() {
            ColType::None
        } else if value == "True" || value == "False" {
            ColType::Bool
        } else if is_python_int(value) || (is_thousands_number(value) && !value.contains('.')) {
            ColType::Int
        } else if is_python_float(value) || is_thousands_number(value) {
            ColType::Float
        } else {
            ColType::Str
        };
        result = result.max(kind);
    }
    result
}

fn pad_cell(text: &str, width: usize, right_align: bool) -> String {
    let length = text.chars().count();
    let padding = width.saturating_sub(length);
    if right_align {
        format!("{}{}", " ".repeat(padding), text)
    } else {
        format!("{}{}", text, " ".repeat(padding))
    }
}

fn render_table(payload: &TablePayload) -> String {
    if payload.num_rows == 0 || payload.num_cols == 0 {
        return String::new();
    }
    let grid = grid(payload);
    let rows: Vec<Vec<String>> = grid
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| cell.text.replace('\n', " ").replace('|', "&#124;"))
                .collect()
        })
        .collect();

    let num_headers = {
        let first_col = payload
            .cells
            .iter()
            .map(|cell| cell.start_col)
            .min()
            .unwrap_or(0);
        let leading_col_flagged_below = grid.iter().enumerate().any(|(row_idx, row)| {
            row_idx > 0
                && row.iter().any(|cell| {
                    cell.column_header && cell.start_col == first_col && cell.start_row == row_idx
                })
        });
        let mut num_headers = 0usize;
        for (row_idx, row) in grid.iter().enumerate() {
            let starting: Vec<&DocCell> = row
                .iter()
                .filter(|cell| cell.start_row == row_idx)
                .collect();
            let carries_body_text = (row_idx > 0 || leading_col_flagged_below)
                && starting.iter().any(|cell| {
                    !cell.column_header
                        && !cell.text.trim().is_empty()
                        && cell.start_col != first_col
                });
            if !starting.iter().any(|cell| cell.column_header) || carries_body_text {
                break;
            }
            num_headers += 1;
        }
        if num_headers == 0
            && !grid.is_empty()
            && !grid
                .iter()
                .skip(1)
                .any(|row| row.iter().any(|cell| cell.column_header))
        {
            num_headers = 1;
        }
        num_headers
    };

    let header = flatten_header_rows(&rows[..num_headers.min(rows.len())], payload.num_cols);
    let body = &rows[num_headers.min(rows.len())..];

    let mut right_align = vec![false; payload.num_cols];
    if !body.is_empty() {
        for (col, align) in right_align.iter_mut().enumerate() {
            let values: Vec<String> = body
                .iter()
                .map(|row| row.get(col).cloned().unwrap_or_default())
                .collect();
            *align = matches!(column_type(&values), ColType::Int | ColType::Float);
        }
    }

    let mut widths = vec![0usize; payload.num_cols];
    for (col, width_slot) in widths.iter_mut().enumerate() {
        let header_width = header
            .get(col)
            .map(|value| value.chars().count())
            .unwrap_or(0);
        let mut width = header_width + 2;
        for row in body {
            if let Some(value) = row.get(col) {
                width = width.max(value.chars().count());
            }
        }
        *width_slot = width;
    }

    let render_row = |cells: &[String]| -> String {
        let padded: Vec<String> = (0..payload.num_cols)
            .map(|col| {
                let text = cells.get(col).map(String::as_str).unwrap_or("");
                format!(" {} ", pad_cell(text, widths[col], right_align[col]))
            })
            .collect();
        format!("|{}|", padded.join("|"))
    };

    let mut lines = Vec::with_capacity(body.len() + 2);
    lines.push(render_row(&header));
    lines.push(format!(
        "|{}|",
        widths
            .iter()
            .map(|width| "-".repeat(width + 2))
            .collect::<Vec<_>>()
            .join("|")
    ));
    for row in body {
        lines.push(render_row(row));
    }
    lines.join("\n")
}

impl DoclingDocument {
    fn text_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item.kind, ItemKind::Text { .. }))
            .count()
    }

    fn picture_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item.kind, ItemKind::Picture { .. }))
            .count()
    }

    fn table_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item.kind, ItemKind::Table(_)))
            .count()
    }

    /// Body child references, in insertion order.
    fn body_refs(&self) -> Vec<String> {
        let mut text = 0usize;
        let mut picture = 0usize;
        let mut table = 0usize;
        let mut refs = Vec::with_capacity(self.items.len());
        for item in &self.items {
            match item.kind {
                ItemKind::Text { .. } => {
                    refs.push(format!("#/texts/{text}"));
                    text += 1;
                }
                ItemKind::Picture { .. } => {
                    refs.push(format!("#/pictures/{picture}"));
                    picture += 1;
                }
                ItemKind::Table(_) => {
                    refs.push(format!("#/tables/{table}"));
                    table += 1;
                }
            }
        }
        refs
    }

    fn prov_json(prov: &Prov) -> Value {
        json!({
            "page_no": prov.page_no,
            "bbox": {
                "l": prov.bbox[0],
                "t": prov.bbox[1],
                "r": prov.bbox[2],
                "b": prov.bbox[3],
                "coord_origin": "TOPLEFT"
            },
            "charspan": [0, 0]
        })
    }

    fn cell_json(cell: &DocCell) -> Value {
        json!({
            "row_span": cell.row_span,
            "col_span": cell.col_span,
            "start_row_offset_idx": cell.start_row,
            "end_row_offset_idx": cell.end_row,
            "start_col_offset_idx": cell.start_col,
            "end_col_offset_idx": cell.end_col,
            "text": cell.text,
            "column_header": cell.column_header,
            "row_header": false,
            "row_section": false,
            "fillable": false
        })
    }

    /// Export the document dict with referenced picture URIs.
    fn to_value(&self, picture_uris: &IndexMap<usize, String>) -> Value {
        let refs = self.body_refs();
        let mut texts: Vec<Value> = Vec::new();
        let mut pictures: Vec<Value> = Vec::new();
        let mut tables: Vec<Value> = Vec::new();
        let mut text_index = 0usize;
        let mut picture_index = 0usize;
        let mut table_index = 0usize;

        for (item_index, item) in self.items.iter().enumerate() {
            let prov = [Self::prov_json(&item.prov)];
            match &item.kind {
                ItemKind::Text { label, text, level } => {
                    let mut value = Map::new();
                    value.insert(
                        "self_ref".to_string(),
                        json!(format!("#/texts/{text_index}")),
                    );
                    value.insert("parent".to_string(), json!({"$ref": "#/body"}));
                    value.insert("children".to_string(), json!([]));
                    value.insert("content_layer".to_string(), json!("body"));
                    value.insert("label".to_string(), json!(label));
                    value.insert("prov".to_string(), json!(prov));
                    value.insert("orig".to_string(), json!(text));
                    value.insert("text".to_string(), json!(text));
                    if let Some(level) = level {
                        value.insert("level".to_string(), json!(level));
                    }
                    texts.push(Value::Object(value));
                    text_index += 1;
                }
                ItemKind::Picture { alt, image } => {
                    let mut value = Map::new();
                    value.insert(
                        "self_ref".to_string(),
                        json!(format!("#/pictures/{picture_index}")),
                    );
                    value.insert("parent".to_string(), json!({"$ref": "#/body"}));
                    value.insert("children".to_string(), json!([]));
                    value.insert("content_layer".to_string(), json!("body"));
                    if !alt.is_empty() {
                        value.insert(
                            "meta".to_string(),
                            json!({
                                "description": {
                                    "created_by": "minicpm-ocr",
                                    "text": alt
                                }
                            }),
                        );
                    }
                    value.insert("label".to_string(), json!("picture"));
                    value.insert("prov".to_string(), json!(prov));
                    value.insert("captions".to_string(), json!([]));
                    value.insert("references".to_string(), json!([]));
                    value.insert("footnotes".to_string(), json!([]));
                    if let (Some(image), Some(uri)) = (image, picture_uris.get(&item_index)) {
                        value.insert(
                            "image".to_string(),
                            json!({
                                "mimetype": "image/png",
                                "dpi": 96,
                                "size": {
                                    "width": image.width() as f64,
                                    "height": image.height() as f64
                                },
                                "uri": uri
                            }),
                        );
                    }
                    value.insert("annotations".to_string(), json!([]));
                    pictures.push(Value::Object(value));
                    picture_index += 1;
                }
                ItemKind::Table(payload) => {
                    let table_grid = grid(payload);
                    let table_cells: Vec<Value> =
                        payload.cells.iter().map(Self::cell_json).collect();
                    let grid_cells: Vec<Value> = table_grid
                        .iter()
                        .map(|row| Value::Array(row.iter().map(Self::cell_json).collect()))
                        .collect();
                    let mut value = Map::new();
                    value.insert(
                        "self_ref".to_string(),
                        json!(format!("#/tables/{table_index}")),
                    );
                    value.insert("parent".to_string(), json!({"$ref": "#/body"}));
                    value.insert("children".to_string(), json!([]));
                    value.insert("content_layer".to_string(), json!("body"));
                    value.insert("label".to_string(), json!("table"));
                    value.insert("prov".to_string(), json!(prov));
                    value.insert("captions".to_string(), json!([]));
                    value.insert("references".to_string(), json!([]));
                    value.insert("footnotes".to_string(), json!([]));
                    value.insert(
                        "data".to_string(),
                        json!({
                            "table_cells": table_cells,
                            "num_rows": payload.num_rows,
                            "num_cols": payload.num_cols,
                            "orientation": "rot_0",
                            "grid": grid_cells
                        }),
                    );
                    value.insert("annotations".to_string(), json!([]));
                    tables.push(Value::Object(value));
                    table_index += 1;
                }
            }
        }

        let children: Vec<Value> = refs
            .iter()
            .map(|reference| json!({"$ref": reference}))
            .collect();
        let root = |layer: &str| -> Value {
            json!({
                "self_ref": format!("#/{layer}"),
                "children": children,
                "content_layer": layer,
                "name": "_root_",
                "label": "unspecified"
            })
        };
        let mut furniture = Map::new();
        furniture.insert("self_ref".to_string(), json!("#/furniture"));
        furniture.insert("children".to_string(), json!([]));
        furniture.insert("content_layer".to_string(), json!("furniture"));
        furniture.insert("name".to_string(), json!("_root_"));
        furniture.insert("label".to_string(), json!("unspecified"));

        let mut pages = Map::new();
        for (page_no, size) in &self.pages {
            pages.insert(
                page_no.to_string(),
                json!({
                    "size": {
                        "width": size[0],
                        "height": size[1]
                    },
                    "page_no": page_no
                }),
            );
        }

        json!({
            "schema_name": "DoclingDocument",
            "version": DOCLING_VERSION,
            "name": self.name,
            "furniture": Value::Object(furniture),
            "body": root("body"),
            "groups": [],
            "texts": texts,
            "pictures": pictures,
            "tables": tables,
            "key_value_items": [],
            "form_items": [],
            "pages": Value::Object(pages)
        })
    }

    /// Export body Markdown, referencing pictures through `image_uris`.
    fn to_markdown(&self, image_uris: &IndexMap<usize, String>) -> String {
        let mut parts: Vec<String> = Vec::new();
        for (item_index, item) in self.items.iter().enumerate() {
            match &item.kind {
                ItemKind::Text { label, text, level } => {
                    let rendered = match *label {
                        "section_header" => {
                            let heading = markdown_text(&text.replace('\n', " "));
                            let hashes = (level.unwrap_or(1) + 1).min(6);
                            format!("{} {heading}", "#".repeat(hashes))
                        }
                        "formula" => {
                            if text.is_empty() {
                                String::new()
                            } else {
                                format!("$${text}$$")
                            }
                        }
                        "code" => code_block(text),
                        _ => markdown_text(&md_line_breaks(text)),
                    };
                    if !rendered.is_empty() {
                        parts.push(rendered);
                    }
                }
                ItemKind::Picture { alt, image } => {
                    let mut chunks: Vec<String> = Vec::new();
                    if let (Some(_), Some(uri)) = (image, image_uris.get(&item_index)) {
                        chunks.push(format!("![Image]({})", uri.replace('\\', "/")));
                    } else {
                        chunks.push("<!-- image -->".to_string());
                    }
                    if !alt.is_empty() {
                        chunks.push(alt.clone());
                    }
                    parts.push(chunks.join("\n\n"));
                }
                ItemKind::Table(payload) => {
                    let rendered = render_table(payload);
                    if !rendered.is_empty() {
                        parts.push(rendered);
                    }
                }
            }
        }
        parts.join("\n\n")
    }

    /// Resolve the artifacts directory the way docling-core does.
    fn artifacts_path(filename: &Path, artifacts_dir: Option<&Path>) -> (PathBuf, PathBuf) {
        let parent = filename
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .to_path_buf();
        let artifacts = match artifacts_dir {
            Some(dir) => dir.to_path_buf(),
            None => {
                let stem = filename
                    .file_stem()
                    .map(|value| value.to_string_lossy().into_owned())
                    .unwrap_or_default();
                PathBuf::from(format!("{stem}_artifacts"))
            }
        };
        let absolute = if artifacts.is_absolute() {
            artifacts.clone()
        } else {
            parent.join(&artifacts)
        };
        let relative = absolute
            .strip_prefix(&parent)
            .map(Path::to_path_buf)
            .unwrap_or(absolute);
        (parent.join(artifacts), relative)
    }

    /// Write picture PNG artifacts; returns item index -> stored file name.
    fn write_artifacts(&self, artifacts_dir: &Path) -> Result<IndexMap<usize, String>> {
        std::fs::create_dir_all(artifacts_dir)?;
        let mut uris = IndexMap::new();
        let mut count = 0usize;
        for (item_index, item) in self.items.iter().enumerate() {
            if let ItemKind::Picture { image, .. } = &item.kind {
                if let Some(image) = image {
                    let mut hasher = Sha256::new();
                    hasher.update(image.as_raw());
                    let hash = hasher.finalize();
                    let hex: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
                    let file_name = format!("image_{count:06}_{hex}.png");
                    save_png(image, &artifacts_dir.join(&file_name))?;
                    uris.insert(item_index, file_name);
                }
                count += 1;
            }
        }
        Ok(uris)
    }

    fn uri_for(relative_dir: &Path, file_name: &str) -> String {
        let dir = relative_dir.to_string_lossy();
        if dir.is_empty() || dir == "." {
            file_name.to_string()
        } else {
            format!("{dir}\\{file_name}")
        }
    }

    /// `save_as_json` with `ImageRefMode.REFERENCED`.
    pub fn save_as_json(&self, filename: &Path, artifacts_dir: Option<&Path>) -> Result<()> {
        let (absolute_dir, relative_dir) = Self::artifacts_path(filename, artifacts_dir);
        let written = self.write_artifacts(&absolute_dir)?;
        let mut uris = IndexMap::new();
        for (index, file_name) in &written {
            uris.insert(*index, Self::uri_for(&relative_dir, file_name));
        }
        let value = self.to_value(&uris);
        write_text(filename, &crate::jsonfmt::dumps(&value, true))
    }

    /// `save_as_markdown` with `ImageRefMode.REFERENCED`.
    pub fn save_as_markdown(&self, filename: &Path, artifacts_dir: Option<&Path>) -> Result<()> {
        let (absolute_dir, relative_dir) = Self::artifacts_path(filename, artifacts_dir);
        let written = self.write_artifacts(&absolute_dir)?;
        let mut uris = IndexMap::new();
        for (index, file_name) in &written {
            uris.insert(*index, Self::uri_for(&relative_dir, file_name));
        }
        write_text(filename, &self.to_markdown(&uris))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn body_len(&self) -> usize {
        self.items.len()
    }

    pub fn num_texts(&self) -> usize {
        self.text_count()
    }

    pub fn num_pictures(&self) -> usize {
        self.picture_count()
    }

    pub fn num_tables(&self) -> usize {
        self.table_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_output(page_box: [i32; 4]) -> BatchOutputItem {
        BatchOutputItem {
            markdown: String::new(),
            html: String::new(),
            chunks: Vec::new(),
            raw: String::new(),
            page_box,
            token_count: 0,
            images: IndexMap::new(),
            error: false,
        }
    }

    #[test]
    fn table_markdown_matches_docling() {
        let payload = parse_html_table(
            "<table><tr><td>A</td><td>B</td></tr><tr><td>x</td><td>1</td></tr></table>",
        )
        .unwrap();
        assert_eq!(
            render_table(&payload),
            "| A   |   B |\n|-----|-----|\n| x   |   1 |"
        );
    }

    #[test]
    fn header_spans_flatten() {
        let payload = parse_html_table(
            "<table><tr><th rowspan='2'>A</th><th colspan='2'>B</th></tr><tr><td>x</td><td>1</td></tr></table>",
        )
        .unwrap();
        assert_eq!(
            render_table(&payload),
            "| A   | B   |   B |\n|-----|-----|-----|\n| A   | x   |   1 |"
        );
    }

    #[test]
    fn document_body_and_pages() {
        let document = to_docling_document(&[empty_output([0, 0, 100, 200])], "x", true).unwrap();
        let value = document.to_value(&IndexMap::new());
        assert_eq!(value["name"], "x");
        assert_eq!(value["pages"]["1"]["size"]["width"], 100.0);
        assert_eq!(value["body"]["children"], json!([]));
    }

    #[test]
    fn html_text_collapses_with_spaces() {
        assert_eq!(
            block_text("<p>line one</p><p>line two</p>"),
            "line one line two"
        );
        assert_eq!(block_text("<p>a <b>b</b></p>"), "a b");
    }
}
