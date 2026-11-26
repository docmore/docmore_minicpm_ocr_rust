# Glossary — same term, same meaning in both languages

| Original term | Meaning | Rust name |
| --- | --- | --- |
| `PipelineMode` | One of six alias-selected behaviours (`doc`, `table`, `text`, `formula`, `seal`, `chart`) | `mode::PipelineMode` |
| model alias | `minicpm-ocr-<mode>` name accepted by the HTTP API | `mode::model_aliases()` |
| layout label | PP-DocLayoutV3 class string (`text`, `table`, `display_formula`, …) | `schema::LayoutBox::label`, `layout::LABEL_LIST` |
| `LayoutBox` | Detected region with class, score, integer bbox, reading order, optional polygon | `schema::LayoutBox` |
| order | Reading-order index (1-based after layout post-processing) | `LayoutBox::order` |
| chunk | One assembled block: label + bbox + content (+ asset) | `schema::Chunk` |
| `BatchInputItem` | One page image plus optional forced prompt/type/page index/header override | `schema::BatchInputItem` |
| `BatchOutputItem` | One page result: Markdown, HTML, chunks, raw, page box, tokens, images, error | `schema::BatchOutputItem` |
| OTSL | Table sequence language with `<fcel>/<ecel>/<lcel>/<ucel>/<xcel>/<nl>` tokens | `table` module |
| forced prompt | Whole-page mode prompt (`Table Recognition:` etc.) overriding layout | `BatchInputItem::prompt` |
| task | Routing category (`text`, `table`, `formula`, `inline_formula`, `seal`, `chart`, `skip`, `abandon`) | `prompts::task_for_label` |
| abandon label | Header/footer/aside/footnote/reference regions dropped unless headers are included | `prompts::ABANDON_LABELS` |
| image label | `image`/`header_image`/`footer_image`, saved as assets, never sent to VLM | `prompts::IMAGE_LABELS` |
| `raw` | Concatenated `<label>\ncontent` record of recognized blocks | `BatchOutputItem::raw` |
| page box | `[0, 0, width, height]` of the loaded page in pixels | `BatchOutputItem::page_box` |
| unified-parse/v1 | `/v1/parse` response schema (`pages`, `assets`, `content`, `usage`) | `server::parse::build_parse_result` |
| parse option | `options.*` request knobs; unsupported values return `unsupported_option` | `server::schemas::ParseOptions` |
| `PIPELINE_MODE` | Optional explicit mode override, empty means infer from model alias | `settings::Settings::pipeline_mode` |
| `resolve_model_or_doc` | Library fallback to doc mode for non-alias model names | `mode::resolve_model_or_doc` |
| `OPENAI_API_BASE` | Upstream OpenAI-compatible base URL; bare host gets `/v1` | `settings::Settings::openai_api_base`, `client::normalize_base_url` |
| degenerate repetition | Same trailing token repeated past a length-scaled threshold; triggers a hotter retry | `model::util::detect_repeat_token` |
| layout merge mode | Per-class containment policy (`union`/`large`/`small`) | `layout::LAYOUT_MERGE_MODE` |
| unclip | Expand boxes by width/height ratios after detection | `layout::unclip_boxes` |
| reading-order normalization | Local swaps of stacked same-column text blocks | `layout::normalize_reading_order` |
| `MAX_CONCURRENT` | Server-level limit on in-flight pipeline requests | `server::config::ServeSettings::max_concurrent` |
| partial response | 200 response with `X-MinicpmOcr-Partial: 1` when some pages failed | `server::router` |
| DoclingDocument | Docling’s unified document JSON model | `docling::DoclingDocument` (serialized shape) |
| accept marker | `Accept: text/event-stream`? No: SSE is not supported (`stream=true` → 400) | `server::router` |