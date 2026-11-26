//! Convert engine results to the unified-parse/v1 output schema.

use std::io::Cursor;
use std::sync::OnceLock;

use base64::Engine;
use image::{ExtendedColorType, RgbImage};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::schema::{BatchOutputItem, Chunk};

const IMAGE_LABELS: [&str; 3] = ["image", "header_image", "footer_image"];
const TABLE_LIKE_LABELS: [&str; 2] = ["table", "chart"];

fn block_type(label: &str) -> &'static str {
    match label {
        "text" | "vertical_text" | "content" | "Text" => "paragraph",
        "reference_content" | "reference" => "reference",
        "vision_footnote" | "footnote" => "footnote",
        "doc_title" | "paragraph_title" | "figure_title" => "title",
        "table" => "table",
        "image" | "header_image" | "footer_image" => "image",
        "chart" => "chart",
        "seal" => "seal",
        "formula" | "display_formula" | "inline_formula" => "formula",
        "formula_number" => "formula_number",
        "algorithm" => "algorithm",
        "code" => "code",
        "number" => "page_number",
        "header" => "page_header",
        "footer" => "page_footer",
        "aside_text" => "aside_text",
        "abstract" => "abstract",
        _ => "paragraph",
    }
}

fn title_level(label: &str) -> Option<u32> {
    if label == "doc_title" || label == "Title" {
        return Some(1);
    }
    if matches!(label, "paragraph_title" | "figure_title") {
        return Some(2);
    }
    None
}

fn resolve_chunk_image(result: &BatchOutputItem, chunk: &Chunk) -> Option<RgbImage> {
    if let Some(key) = chunk.asset.as_ref()
        && !key.is_empty()
        && let Some(image) = result.images.get(key)
    {
        return Some(image.clone());
    }
    if !result.images.is_empty() {
        let width = (chunk.bbox[2] - chunk.bbox[0]).max(1) as u32;
        let height = (chunk.bbox[3] - chunk.bbox[1]).max(1) as u32;
        if let Some(image) = result
            .images
            .values()
            .find(|image| image.width() == width && image.height() == height)
        {
            return Some(image.clone());
        }
    }
    None
}

fn image_link_regex() -> &'static Regex {
    static IMAGE_LINK: OnceLock<Regex> = OnceLock::new();
    IMAGE_LINK.get_or_init(|| {
        Regex::new(r"!\[[^\]]*\]\([^)]*\)").unwrap_or_else(|_| unreachable!("static regex"))
    })
}

fn encode_jpeg(image: &RgbImage, quality: u8) -> Option<String> {
    let mut buffer = Cursor::new(Vec::new());
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buffer, quality);
    encoder
        .encode(
            image.as_raw(),
            image.width(),
            image.height(),
            ExtendedColorType::Rgb8,
        )
        .ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(buffer.into_inner()))
}

fn bbox_value(chunk: &Chunk) -> Value {
    Value::Array(
        chunk
            .bbox
            .iter()
            .map(|value| json!(*value as f64))
            .collect(),
    )
}

/// Convert one `BatchOutputItem` into a unified-parse/v1 page + assets.
fn build_page(
    result: &BatchOutputItem,
    page_idx: usize,
    include_images: bool,
    include_bounding_boxes: bool,
) -> (Value, Vec<Value>) {
    let width = result.page_box[2];
    let height = result.page_box[3];
    let mut assets: Vec<Value> = Vec::new();
    let mut blocks_out: Vec<Value> = Vec::new();

    for (block_index, chunk) in result.chunks.iter().enumerate() {
        let label = chunk.label.as_str();
        let btype = block_type(label);
        let bbox = Some(bbox_value(chunk));
        let level = title_level(label);
        let raw_content = chunk.content.as_str();

        let mut content_dict = Map::new();
        let mut image_payload: Option<(String, &'static str)> = None;

        if TABLE_LIKE_LABELS.contains(&btype) && !raw_content.is_empty() {
            content_dict.insert("html".to_string(), json!(raw_content.trim()));
        } else if btype == "formula" && !raw_content.is_empty() {
            content_dict.insert("latex".to_string(), json!(raw_content.trim()));
            content_dict.insert("format".to_string(), json!("latex"));
        } else if btype == "code" && !raw_content.is_empty() {
            content_dict.insert("code".to_string(), json!(raw_content.trim()));
        } else if IMAGE_LABELS.contains(&btype) {
            if include_images
                && let Some(image) = resolve_chunk_image(result, chunk)
                && let Some(encoded) = encode_jpeg(&image, 85)
            {
                image_payload = Some((encoded.clone(), "image/jpeg"));
                content_dict.insert("base64".to_string(), json!(encoded));
                content_dict.insert("mime_type".to_string(), json!("image/jpeg"));
            }
            if !raw_content.is_empty() {
                content_dict.insert("caption".to_string(), json!(raw_content.trim()));
            }
        } else if !raw_content.is_empty() {
            content_dict.insert("text".to_string(), json!(raw_content.trim()));
        }

        let block_id = format!("p{page_idx}-b{block_index}");
        let mut block = Map::new();
        block.insert("id".to_string(), json!(block_id));
        block.insert("type".to_string(), json!(btype));
        block.insert("reading_order".to_string(), json!(block_index));
        block.insert("content".to_string(), Value::Object(content_dict));
        if include_bounding_boxes && let Some(bbox) = bbox.clone() {
            block.insert("bbox".to_string(), bbox);
        }
        if let Some(level) = level {
            block.insert("level".to_string(), json!(level));
        }
        if label != btype {
            block.insert("meta".to_string(), json!({"source_label": label}));
        }

        if IMAGE_LABELS.contains(&btype) {
            let mut asset = Map::new();
            asset.insert("id".to_string(), json!(block_id));
            asset.insert("type".to_string(), json!(btype));
            asset.insert("page_index".to_string(), json!(page_idx));
            if include_bounding_boxes && let Some(bbox) = bbox {
                asset.insert("bbox".to_string(), bbox);
            }
            match image_payload {
                Some((encoded, mime)) => {
                    asset.insert("base64".to_string(), json!(encoded));
                    asset.insert("mime_type".to_string(), json!(mime));
                }
                None => {
                    asset.insert("base64".to_string(), Value::Null);
                }
            }
            assets.push(Value::Object(asset));
        }

        blocks_out.push(Value::Object(block));
    }

    let mut page_markdown = result.markdown.clone();
    if !include_images {
        page_markdown = image_link_regex()
            .replace_all(&page_markdown, "")
            .trim()
            .to_string();
    }

    let page = json!({
        "index": page_idx,
        "number": page_idx + 1,
        "size": {
            "width": width,
            "height": height,
            "unit": "px",
            "dpi": 200
        },
        "markdown": page_markdown,
        "blocks": blocks_out
    });
    (page, assets)
}

/// Build a unified-parse/v1 response from engine output.
pub fn build_parse_result(
    results: &[BatchOutputItem],
    model_id: &str,
    include_images: bool,
    include_bounding_boxes: bool,
    page_indices: Option<&[usize]>,
) -> Value {
    let mut pages: Vec<Value> = Vec::new();
    let mut all_assets: Vec<Value> = Vec::new();
    let mut total_tokens: u64 = 0;
    let mut warnings: Vec<String> = Vec::new();

    for (position, result) in results.iter().enumerate() {
        let page_idx = page_indices
            .and_then(|indices| indices.get(position).copied())
            .unwrap_or(position);
        if result.error {
            warnings.push(format!("page {}: inference error", page_idx + 1));
            continue;
        }
        let (page, assets) = build_page(result, page_idx, include_images, include_bounding_boxes);
        all_assets.extend(assets);
        total_tokens += result.token_count;
        pages.push(page);
    }

    let content = pages
        .iter()
        .filter_map(|page| page.get("markdown").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n\n---\n\n");

    json!({
        "id": format!("ocr-{}", short_uuid()),
        "object": "parse.result",
        "created": crate::server::unix_now(),
        "model": model_id,
        "schema": "unified-parse/v1",
        "finish_reason": "stop",
        "pages": pages,
        "assets": all_assets,
        "content": content,
        "annotation": null,
        "usage": {
            "prompt_tokens": 0,
            "completion_tokens": total_tokens,
            "total_tokens": total_tokens,
            "pages_processed": pages.len()
        },
        "warnings": warnings
    })
}

/// First 12 hex digits of a random UUID (Python `uuid4().hex[:12]`).
pub fn short_uuid() -> String {
    uuid::Uuid::new_v4()
        .simple()
        .to_string()
        .chars()
        .take(12)
        .collect()
}
