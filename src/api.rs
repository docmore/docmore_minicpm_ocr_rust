//! High-level conversion API shared by the CLI and library users.
//!
//! `convert` turns a PDF/image file (or a directory of them) into Markdown /
//! HTML / structured JSON and optionally a DoclingDocument.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::docling;
use crate::error::{Error, Result};
use crate::fsutil::write_text;
use crate::input::load_file;
use crate::model::InferenceManager;
use crate::schema::{BatchInputItem, BatchOutputItem};
use crate::settings::settings;

pub const SUPPORTED_EXTENSIONS: [&str; 8] = [
    ".pdf", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".tiff", ".bmp",
];

pub type Progress<'a> = &'a dyn Fn(&str);

/// Get the list of supported image/PDF files from a file or directory path.
pub fn get_supported_files(input_path: &Path) -> Result<Vec<PathBuf>> {
    if input_path.is_file() {
        let suffix = input_path
            .extension()
            .map(|ext| format!(".{}", ext.to_string_lossy()))
            .unwrap_or_default();
        if SUPPORTED_EXTENSIONS.contains(&suffix.to_lowercase().as_str()) {
            return Ok(vec![input_path.to_path_buf()]);
        }
        return Err(Error::value(format!("Unsupported file type: {suffix}")));
    }
    if input_path.is_dir() {
        let mut files = Vec::new();
        if let Ok(entries) = std::fs::read_dir(input_path) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let suffix = path
                    .extension()
                    .map(|ext| format!(".{}", ext.to_string_lossy().to_lowercase()))
                    .unwrap_or_default();
                if SUPPORTED_EXTENSIONS.contains(&suffix.as_str()) {
                    files.push(path);
                }
            }
        }
        files.sort_by(|a, b| {
            let a_name = a.to_string_lossy().to_lowercase();
            let b_name = b.to_string_lossy().to_lowercase();
            a_name.cmp(&b_name).then_with(|| a.cmp(b))
        });
        files.dedup();
        return Ok(files);
    }
    Err(Error::not_found(format!(
        "Path does not exist: {}",
        input_path.display()
    )))
}

/// Return a key unique within one merged output directory.
fn dedupe_image_key(key: &str, page_num: usize, used: &HashSet<String>) -> String {
    if !used.contains(key) {
        return key.to_string();
    }
    let name = Path::new(key)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| key.to_string());
    let candidate = format!("imgs/page_{:04}/{name}", page_num + 1);
    if !used.contains(&candidate) {
        return candidate;
    }
    let path = Path::new(&name);
    let stem = path
        .file_stem()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let suffix = path
        .extension()
        .map(|value| format!(".{}", value.to_string_lossy()))
        .unwrap_or_default();
    let mut counter = 2;
    loop {
        let candidate = format!("imgs/page_{:04}/{stem}_{counter}{suffix}", page_num + 1);
        if !used.contains(&candidate) {
            return candidate;
        }
        counter += 1;
    }
}

fn ints_to_value(values: &[i32]) -> Value {
    Value::Array(values.iter().map(|&value| json!(value)).collect())
}

/// Save merged OCR results for all pages; returns the per-file output dir.
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors the reference implementation's parameter list"
)]
pub fn save_merged_output(
    output_dir: &Path,
    file_name: &str,
    results: &[BatchOutputItem],
    save_images: bool,
    save_html: bool,
    save_json: bool,
    paginate_output: bool,
    docling_format: bool,
    progress: Progress<'_>,
) -> Result<PathBuf> {
    let safe_name = Path::new(file_name)
        .file_stem()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_name.to_string());
    let file_output_dir = output_dir.join(&safe_name);
    std::fs::create_dir_all(&file_output_dir)?;

    let mut all_markdown: Vec<String> = Vec::new();
    let mut all_html: Vec<String> = Vec::new();
    let mut all_metadata: Vec<Value> = Vec::new();
    let mut document_pages: Vec<Value> = Vec::new();
    let mut total_tokens: u64 = 0;
    let mut total_chunks: usize = 0;
    let mut total_images: usize = 0;
    let mut used_image_keys: HashSet<String> = HashSet::new();

    for (page_num, result) in results.iter().enumerate() {
        if page_num > 0 && paginate_output {
            all_markdown.push(format!("\n\n{page_num}{}\n\n", "-".repeat(48)));
            all_html.push(format!("\n\n<!-- Page {} -->\n\n", page_num + 1));
        }

        let mut page_markdown = result.markdown.clone();
        let mut page_html = result.html.clone();
        let mut image_key_map: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();

        if save_images && !result.images.is_empty() {
            for (img_name, image) in &result.images {
                let new_name = dedupe_image_key(img_name, page_num, &used_image_keys);
                used_image_keys.insert(new_name.clone());
                image_key_map.insert(img_name.clone(), new_name.clone());
                if &new_name != img_name {
                    page_markdown =
                        page_markdown.replace(&format!("]({img_name})"), &format!("]({new_name})"));
                    page_html =
                        page_html.replace(&format!("]({img_name})"), &format!("]({new_name})"));
                }
                crate::input::save_png(image, &file_output_dir.join(&new_name))?;
            }
        }

        all_markdown.push(page_markdown.clone());
        all_html.push(page_html.clone());

        if !paginate_output && page_num < results.len() - 1 {
            all_markdown.push("\n\n".to_string());
            all_html.push("\n\n".to_string());
        }

        total_tokens += result.token_count;
        total_chunks += result.chunks.len();
        total_images += result.images.len();

        all_metadata.push(json!({
            "page_num": page_num,
            "page_box": ints_to_value(&result.page_box),
            "token_count": result.token_count,
            "num_chunks": result.chunks.len(),
            "num_images": result.images.len(),
        }));

        let mut blocks: Vec<Value> = Vec::new();
        for (block_index, chunk) in result.chunks.iter().enumerate() {
            let mut block = Map::new();
            block.insert(
                "id".to_string(),
                json!(format!("p{page_num}-b{block_index}")),
            );
            block.insert("reading_order".to_string(), json!(block_index));
            block.insert("label".to_string(), json!(chunk.label));
            block.insert("bbox".to_string(), ints_to_value(&chunk.bbox));
            block.insert("content".to_string(), json!(chunk.content));
            if let Some(asset) = chunk.asset.as_ref()
                && !asset.is_empty()
            {
                block.insert(
                    "asset".to_string(),
                    json!(
                        image_key_map
                            .get(asset)
                            .cloned()
                            .unwrap_or_else(|| asset.clone())
                    ),
                );
            }
            blocks.push(Value::Object(block));
        }
        document_pages.push(json!({
            "page_num": page_num,
            "page_box": ints_to_value(&result.page_box),
            "markdown": page_markdown,
            "blocks": blocks,
        }));
    }

    if docling_format {
        let document = docling::to_docling_document(results, &safe_name, true)?;
        let json_path = file_output_dir.join(format!("{safe_name}.docling.json"));
        document.save_as_json(&json_path, Some(Path::new("pictures")))?;
        let md_path = file_output_dir.join(format!("{safe_name}.docling.md"));
        document.save_as_markdown(&md_path, Some(Path::new("pictures")))?;
        progress(&format!("  Saved docling: {}", json_path.display()));
    }

    let markdown_path = file_output_dir.join(format!("{safe_name}.md"));
    write_text(&markdown_path, &all_markdown.concat())?;

    if save_html {
        let html_path = file_output_dir.join(format!("{safe_name}.html"));
        write_text(&html_path, &all_html.concat())?;
    }

    if save_json {
        let document = json!({
            "file_name": file_name,
            "model": settings().openai_model_name,
            "num_pages": results.len(),
            "total_token_count": total_tokens,
            "pages": document_pages,
        });
        let json_path = file_output_dir.join(format!("{safe_name}.json"));
        write_text(&json_path, &crate::jsonfmt::dumps(&document, false))?;
    }

    let metadata = json!({
        "file_name": file_name,
        "num_pages": results.len(),
        "total_token_count": total_tokens,
        "total_chunks": total_chunks,
        "total_images": total_images,
        "pages": all_metadata,
    });
    let metadata_path = file_output_dir.join(format!("{safe_name}_metadata.json"));
    write_text(&metadata_path, &crate::jsonfmt::dumps(&metadata, true))?;

    progress(&format!(
        "  Saved: {} ({} page(s))",
        markdown_path.display(),
        results.len()
    ));
    Ok(file_output_dir)
}

/// Convert a file (or every supported file in a directory) to Markdown/HTML.
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors the reference implementation's parameter list"
)]
pub fn convert(
    input_path: &Path,
    output_path: &Path,
    page_range: Option<&str>,
    max_output_tokens: Option<u32>,
    max_workers: Option<usize>,
    max_retries: Option<u32>,
    save_html: bool,
    save_json: bool,
    batch_size: Option<usize>,
    paginate_output: bool,
    output_format: &str,
    model: Option<&InferenceManager>,
    progress: Progress<'_>,
) -> Result<PathBuf> {
    if output_format != "default" && output_format != "docling" {
        return Err(Error::value(format!(
            "output_format must be 'default' or 'docling': {}",
            crate::pyutil::repr_str(output_format)
        )));
    }
    let batch_size = batch_size.unwrap_or(28).max(1);
    let owned_model;
    let model = match model {
        Some(model) => model,
        None => {
            progress("Loading engine...");
            owned_model = InferenceManager::new(
                None,
                max_workers,
                None,
                None,
                max_output_tokens,
                max_retries,
                None,
            )?;
            &owned_model
        }
    };

    std::fs::create_dir_all(output_path)?;
    let files_to_process = get_supported_files(input_path)?;
    progress(&format!(
        "Found {} file(s) to process.",
        files_to_process.len()
    ));
    if files_to_process.is_empty() {
        return Ok(output_path.to_path_buf());
    }

    for (file_idx, file_path) in files_to_process.iter().enumerate() {
        let file_idx = file_idx + 1;
        let file_name = file_path
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        progress(&format!(
            "[{file_idx}/{}] Processing: {file_name}",
            files_to_process.len()
        ));
        let result = (|| -> Result<()> {
            let images = load_file(&file_path.to_string_lossy(), page_range)?;
            progress(&format!("  Loaded {} page(s)", images.len()));
            let mut all_results: Vec<BatchOutputItem> = Vec::new();
            let mut batch_start = 0usize;
            while batch_start < images.len() {
                let batch_end = (batch_start + batch_size).min(images.len());
                let batch: Vec<BatchInputItem> = images[batch_start..batch_end]
                    .iter()
                    .enumerate()
                    .map(|(offset, image)| {
                        let mut item = BatchInputItem::new(image.clone());
                        item.page_index = Some(batch_start + offset);
                        item
                    })
                    .collect();
                progress(&format!(
                    "  Processing pages {}-{}...",
                    batch_start + 1,
                    batch_end
                ));
                all_results.extend(model.generate(&batch));
                batch_start = batch_end;
            }
            save_merged_output(
                output_path,
                &file_name,
                &all_results,
                true,
                save_html,
                save_json,
                paginate_output,
                output_format == "docling",
                progress,
            )?;
            Ok(())
        })();
        match result {
            Ok(()) => progress(&format!("  Completed: {file_name}")),
            Err(err) => progress(&format!("  Error processing {file_name}: {err}")),
        }
    }
    Ok(output_path.to_path_buf())
}
