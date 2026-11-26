//! Inference manager — the MiniCPM-OCR two-stage pipeline.
//!
//! 1. Layout detection (PP-DocLayoutV3 ONNX) produces regions in reading order;
//!    failure or an empty result falls back to one whole-page text region.
//! 2. Every region is cropped and sent to the OpenAI-compatible MiniCPM-OCR
//!    endpoint with the prompt routed by its label.
//! 3. Outputs are normalized (OTSL -> HTML, LaTeX) and assembled in reading
//!    order into Markdown, structured chunks and image assets.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use image::RgbImage;

use crate::error::Result;
use crate::geometry::filter_overlap_boxes;
use crate::layout::{
    PPDocLayoutV3Onnx, layout_available as onnx_layout_available, normalize_reading_order,
};
use crate::mode::{DOC, PipelineMode, resolve_model_or_doc, resolve_pipeline_mode};
use crate::postprocess::{
    format_markdown_block, image_filename, image_markdown, normalize_region_content,
    prettify_markdown,
};
use crate::prompts::{is_image_label, prompt_for_label, task_for_label, task_for_prompt};
use crate::schema::{BatchInputItem, BatchOutputItem, Chunk, GenerationResult, LayoutBox};
use crate::settings::settings;

pub mod client;
pub mod util;

use client::VLMClient;

pub fn layout_available() -> bool {
    onnx_layout_available()
}

fn fallback_box(width: u32, height: u32) -> LayoutBox {
    LayoutBox::new(0, "text", 1.0, [0, 0, width as i32, height as i32], Some(0))
}

fn crop(image: &RgbImage, coordinate: [i32; 4]) -> RgbImage {
    let [x1, y1, x2, y2] = coordinate;
    image::imageops::crop_imm(
        image,
        x1.max(0) as u32,
        y1.max(0) as u32,
        (x2 - x1).max(0) as u32,
        (y2 - y1).max(0) as u32,
    )
    .to_image()
}

/// Run `f` over `items` with at most `workers` threads, preserving order.
fn parallel_map<T, U, F>(items: &[T], workers: usize, f: F) -> Vec<U>
where
    T: Sync,
    U: Send,
    F: Fn(usize, &T) -> U + Sync,
{
    if items.is_empty() {
        return Vec::new();
    }
    if items.len() == 1 || workers <= 1 {
        return items
            .iter()
            .enumerate()
            .map(|(idx, item)| f(idx, item))
            .collect();
    }
    let worker_count = workers.min(items.len()).max(1);
    let results: Mutex<Vec<Option<U>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= items.len() {
                        break;
                    }
                    let value = f(index, &items[index]);
                    if let Ok(mut guard) = results.lock() {
                        guard[index] = Some(value);
                    }
                }
            });
        }
    });
    let mut guard = match results.into_inner() {
        Ok(guard) => guard,
        // INFALLIBLE: worker closures never panic; poison can only come from
        // an unrelated panic in this scope.
        Err(poisoned) => poisoned.into_inner(),
    };
    guard
        .drain(..)
        .enumerate()
        .filter_map(|(idx, value)| value.or_else(|| Some(f(idx, &items[idx]))))
        .collect()
}

struct RegionTask {
    index: usize,
    prompt: String,
    task: &'static str,
    crop: RgbImage,
}

/// Two-stage layout-then-recognize manager backed by a [`VLMClient`].
pub struct InferenceManager {
    pub client: VLMClient,
    pub max_workers: usize,
    pub mode: PipelineMode,
    pub use_layout_detection: bool,
    pub include_headers_footers: bool,
    layout_model: Mutex<Option<Arc<PPDocLayoutV3Onnx>>>,
    layout_failed: AtomicBool,
    layout_cpu_fallback: AtomicBool,
    layout_lock: Mutex<()>,
}

impl InferenceManager {
    pub fn new(
        client: Option<VLMClient>,
        max_workers: Option<usize>,
        use_layout_detection: Option<bool>,
        include_headers_footers: Option<bool>,
        max_output_tokens: Option<u32>,
        max_retries: Option<u32>,
        mode: Option<&str>,
    ) -> Result<Self> {
        let client = match client {
            Some(client) => client,
            None => VLMClient::new(
                None,
                None,
                None,
                max_output_tokens,
                None,
                None,
                max_retries,
                None,
            ),
        };
        let current = settings();
        let max_workers = match max_workers {
            Some(value) if value > 0 => value,
            _ => current.max_workers,
        };
        let explicit_mode = mode.map(str::to_string).unwrap_or_default();
        let mode = if !explicit_mode.is_empty() {
            resolve_pipeline_mode(
                None,
                Some(&explicit_mode),
                crate::mode::DEFAULT_MODEL_PREFIX,
            )?
        } else if !current.pipeline_mode.is_empty() {
            resolve_pipeline_mode(
                None,
                Some(&current.pipeline_mode),
                crate::mode::DEFAULT_MODEL_PREFIX,
            )?
        } else {
            resolve_model_or_doc(Some(&client.model_name))
        };
        Ok(Self {
            client,
            max_workers: max_workers.max(1),
            mode,
            use_layout_detection: use_layout_detection.unwrap_or(current.use_layout_detection),
            include_headers_footers: include_headers_footers
                .unwrap_or(current.include_headers_footers),
            layout_model: Mutex::new(None),
            layout_failed: AtomicBool::new(false),
            layout_cpu_fallback: AtomicBool::new(false),
            layout_lock: Mutex::new(()),
        })
    }

    pub fn doc() -> Result<Self> {
        Self::new(None, None, None, None, None, None, Some(DOC.name))
    }

    fn build_layout(&self, provider: &str) -> Result<PPDocLayoutV3Onnx> {
        PPDocLayoutV3Onnx::new(
            std::path::Path::new(&settings().layout_model_dir),
            Some(vec!["CPUExecutionProvider".to_string()]),
            None,
            Some(provider),
            settings().layout_target_size,
        )
    }

    fn layout(&self) -> Result<Arc<PPDocLayoutV3Onnx>> {
        {
            let guard = self
                .layout_model
                .lock()
                .map_err(|_| crate::error::Error::runtime("layout model lock poisoned"))?;
            if let Some(model) = guard.as_ref() {
                return Ok(Arc::clone(model));
            }
        }
        let _guard = self
            .layout_lock
            .lock()
            .map_err(|_| crate::error::Error::runtime("layout lock poisoned"))?;
        let mut guard = self
            .layout_model
            .lock()
            .map_err(|_| crate::error::Error::runtime("layout model lock poisoned"))?;
        if let Some(model) = guard.as_ref() {
            return Ok(Arc::clone(model));
        }
        let model = Arc::new(self.build_layout(&settings().layout_provider)?);
        *guard = Some(Arc::clone(&model));
        Ok(model)
    }

    fn fallback_layout(&self) -> Option<Arc<PPDocLayoutV3Onnx>> {
        let _guard = self.layout_lock.lock().ok()?;
        if self.layout_failed.load(Ordering::SeqCst) {
            return None;
        }
        if self.layout_cpu_fallback.load(Ordering::SeqCst)
            && let Ok(guard) = self.layout_model.lock()
            && let Some(model) = guard.as_ref()
        {
            return Some(Arc::clone(model));
        }
        self.layout_cpu_fallback.store(true, Ordering::SeqCst);
        match self.build_layout("cpu") {
            Ok(model) => {
                let model = Arc::new(model);
                if let Ok(mut guard) = self.layout_model.lock() {
                    *guard = Some(Arc::clone(&model));
                }
                Some(model)
            }
            Err(err) => {
                self.layout_failed.store(true, Ordering::SeqCst);
                println!("[minicpm-ocr] CPU layout fallback failed ({err}); using whole-page OCR");
                None
            }
        }
    }

    fn predict_layout(&self, image: &RgbImage) -> Result<Vec<LayoutBox>> {
        let current = settings();
        let model = self.layout()?;
        let boxes = model.predict_image(
            image,
            current.layout_threshold,
            current.layout_nms,
            current.layout_unclip_ratio,
            true,
        )?;
        Ok(normalize_reading_order(&filter_overlap_boxes(&boxes)))
    }

    fn detect_boxes(&self, image: &RgbImage) -> (Vec<LayoutBox>, bool) {
        let (width, height) = image.dimensions();
        if self.use_layout_detection && !self.layout_failed.load(Ordering::SeqCst) {
            match self.predict_layout(image) {
                Ok(boxes) if !boxes.is_empty() => return (boxes, true),
                Ok(_) => {}
                Err(err) => {
                    if let Some(_model) = self.fallback_layout() {
                        match self.predict_layout(image) {
                            Ok(boxes) if !boxes.is_empty() => return (boxes, true),
                            Ok(_) => {}
                            Err(cpu_err) => {
                                self.layout_failed.store(true, Ordering::SeqCst);
                                println!(
                                    "[minicpm-ocr] layout detection failed ({cpu_err}); using whole-page OCR"
                                );
                            }
                        }
                    } else {
                        self.layout_failed.store(true, Ordering::SeqCst);
                        println!(
                            "[minicpm-ocr] layout detection failed ({err}); using whole-page OCR"
                        );
                    }
                }
            }
        }
        (vec![fallback_box(width, height)], false)
    }

    fn generate_one(&self, item: &BatchInputItem) -> BatchOutputItem {
        let image = &item.image;
        let (width, height) = image.dimensions();
        let page_box = [0, 0, width as i32, height as i32];
        let current = settings();

        let forced_prompt: Option<String> = if let Some(prompt) = item.prompt.as_ref() {
            if !prompt.is_empty() {
                Some(prompt.clone())
            } else if !self.mode.use_layout {
                self.mode.prompt.map(ToString::to_string)
            } else {
                None
            }
        } else if !self.mode.use_layout {
            self.mode.prompt.map(ToString::to_string)
        } else {
            None
        };
        let forced_label: Option<String> = if item.prompt.as_ref().is_some_and(|p| !p.is_empty()) {
            item.prompt_type.clone().filter(|label| !label.is_empty())
        } else if !self.mode.use_layout {
            item.prompt_type
                .clone()
                .filter(|label| !label.is_empty())
                .or_else(|| self.mode.block_label.map(ToString::to_string))
        } else {
            None
        };

        let boxes = if forced_prompt.is_some() {
            let label = forced_label.clone().unwrap_or_else(|| "text".to_string());
            vec![LayoutBox::new(
                0,
                label,
                1.0,
                [0, 0, width as i32, height as i32],
                Some(0),
            )]
        } else {
            self.detect_boxes(image).0
        };

        let include_headers_footers = item
            .include_headers_footers
            .unwrap_or(self.include_headers_footers);

        let mut tasks: Vec<RegionTask> = Vec::new();
        let mut images: indexmap::IndexMap<String, RgbImage> = indexmap::IndexMap::new();
        let mut image_links: Vec<(usize, String)> = Vec::new();
        let mut asset_keys: Vec<(usize, String)> = Vec::new();

        for (index, layout_box) in boxes.iter().enumerate() {
            let label = layout_box.label.as_str();
            let [x1, y1, x2, y2] = layout_box.coordinate;
            if x2 <= x1 || y2 <= y1 {
                continue;
            }
            if is_image_label(label) {
                if ["header_image", "footer_image"].contains(&label) && !include_headers_footers {
                    continue;
                }
                let crop = crop(image, layout_box.coordinate);
                let key = image_filename(label, layout_box.coordinate, item.page_index);
                images.insert(key.clone(), crop);
                asset_keys.push((index, key));
                image_links.push((
                    index,
                    image_markdown(label, layout_box.coordinate, item.page_index),
                ));
                continue;
            }
            if label == "formula_number" && !current.show_formula_number {
                continue;
            }
            let prompt = match forced_prompt.as_ref() {
                Some(prompt) => Some(prompt.clone()),
                None => prompt_for_label(
                    label,
                    include_headers_footers,
                    current.use_seal_recognition,
                    current.use_chart_recognition,
                )
                .map(ToString::to_string),
            };
            let task = if let Some(forced) = forced_prompt.as_ref() {
                if let Some(label) = forced_label.as_ref() {
                    task_for_label(label)
                } else {
                    task_for_prompt(forced)
                }
            } else {
                task_for_label(label)
            };
            let Some(prompt) = prompt else {
                if task == "seal" || task == "chart" {
                    let crop = crop(image, layout_box.coordinate);
                    let key = image_filename(label, layout_box.coordinate, item.page_index);
                    images.insert(key.clone(), crop);
                    asset_keys.push((index, key));
                    image_links.push((
                        index,
                        image_markdown(label, layout_box.coordinate, item.page_index),
                    ));
                }
                continue;
            };
            tasks.push(RegionTask {
                index,
                prompt,
                task,
                crop: crop(image, layout_box.coordinate),
            });
        }

        let mut contents: std::collections::HashMap<usize, String> =
            std::collections::HashMap::new();
        let mut token_count = 0u64;
        let mut failures = 0usize;
        if !tasks.is_empty() {
            let results = parallel_map(&tasks, self.max_workers, |_, task| {
                self.client.complete(&task.crop, Some(&task.prompt))
            });
            for (task, result) in tasks.iter().zip(results) {
                if result.error {
                    failures += 1;
                    continue;
                }
                token_count += result.token_count;
                let content =
                    normalize_region_content(&boxes[task.index].label, task.task, &result.raw);
                if !content.trim().is_empty() {
                    contents.insert(task.index, content);
                }
            }
        }

        let mut chunks: Vec<Chunk> = Vec::new();
        let mut markdown_parts: Vec<String> = Vec::new();
        let mut raw_parts: Vec<String> = Vec::new();
        for (index, layout_box) in boxes.iter().enumerate() {
            if let Some((_, link)) = image_links.iter().find(|(idx, _)| *idx == index) {
                chunks.push(Chunk {
                    label: layout_box.label.clone(),
                    bbox: layout_box.coordinate,
                    content: String::new(),
                    asset: asset_keys
                        .iter()
                        .find(|(idx, _)| *idx == index)
                        .map(|(_, key)| key.clone()),
                });
                markdown_parts.push(link.clone());
                continue;
            }
            let Some(content) = contents.remove(&index) else {
                continue;
            };
            chunks.push(Chunk {
                label: layout_box.label.clone(),
                bbox: layout_box.coordinate,
                content: content.clone(),
                asset: None,
            });
            let markdown = format_markdown_block(&layout_box.label, &content);
            if !markdown.is_empty() {
                markdown_parts.push(markdown);
            }
            raw_parts.push(format!("<{}>\n{}", layout_box.label, content));
        }

        let mut markdown = markdown_parts
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        if current.prettify_markdown {
            markdown = prettify_markdown(&markdown);
        }
        let error = markdown.is_empty() && failures > 0;
        BatchOutputItem {
            html: markdown.clone(),
            markdown,
            chunks,
            raw: raw_parts.join("\n\n"),
            page_box,
            token_count,
            images,
            error,
        }
    }

    /// Run the batch through the thread pool, preserving input order.
    pub fn generate(&self, batch: &[BatchInputItem]) -> Vec<BatchOutputItem> {
        if batch.is_empty() {
            return Vec::new();
        }
        if batch.len() == 1 {
            return vec![self.generate_one(&batch[0])];
        }
        parallel_map(batch, self.max_workers, |_, item| self.generate_one(item))
    }
}

// Re-export the prompt imports used by tests and callers.
pub use crate::mode::PipelineMode as Mode;
pub use crate::model::client::VLMClient as Client;

// Keep GenerationResult in this module's public surface for parity with the
// Python package's `model` namespace.
pub type Completion = GenerationResult;
