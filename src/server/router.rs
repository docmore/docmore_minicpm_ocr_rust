//! FastAPI-compatible HTTP service.
//!
//! Request validation, image decoding and response shaping mirror
//! `docmore.minicpm_ocr.server.router`; recognition is delegated to the shared
//! [`InferenceManager`]. The pipeline and remote fetches run on blocking
//! threads, and a semaphore bounds concurrent `/v1/parse` work.

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Map, Value, json};
use tokio::sync::Semaphore;

use crate::input::parse_range_str;
use crate::mode::{
    DEFAULT_MODEL_PREFIX, PipelineMode, default_model_alias, model_aliases, resolve_pipeline_mode,
};
use crate::model::InferenceManager;
use crate::model::client::VLMClient;
use crate::schema::{BatchInputItem, BatchOutputItem};
use crate::settings::{ServeSettings, settings};

use super::images::load_image_source;
use super::parse::build_parse_result;
use super::schemas::{ContentBlock, ParseRequest};

const PARTIAL_HEADER: &str = "X-MinicpmOcr-Partial";

/// Wall-clock seconds (Python `int(time.time())`).
pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn error_body(
    message: impl Into<String>,
    error_type: &str,
    param: Option<&str>,
    code: Option<&str>,
) -> Value {
    json!({
        "error": {
            "message": message.into(),
            "type": error_type,
            "param": param,
            "code": code
        }
    })
}

fn json_response(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}

fn partial_response(status: StatusCode, body: Value, partial: bool) -> Response {
    let mut response = (status, Json(body)).into_response();
    if partial {
        response
            .headers_mut()
            .insert(PARTIAL_HEADER, axum::http::HeaderValue::from_static("1"));
    }
    response
}

fn unsupported_option(param: &str, message: impl Into<String>) -> Response {
    json_response(
        StatusCode::BAD_REQUEST,
        error_body(
            message,
            "invalid_request_error",
            Some(param),
            Some("unsupported_option"),
        ),
    )
}

/// Shared service state.
pub struct ServerState {
    pub settings: ServeSettings,
    pub client: Option<VLMClient>,
    manager: Mutex<Option<Arc<InferenceManager>>>,
    semaphore: Semaphore,
}

impl ServerState {
    fn new(settings: ServeSettings, client: Option<VLMClient>) -> Self {
        let permits = settings.max_concurrent.max(1);
        Self {
            settings,
            client,
            manager: Mutex::new(None),
            semaphore: Semaphore::new(permits),
        }
    }

    fn manager(&self) -> crate::error::Result<Arc<InferenceManager>> {
        let mut guard = self
            .manager
            .lock()
            .map_err(|_| crate::error::Error::runtime("manager lock poisoned"))?;
        if let Some(manager) = guard.as_ref() {
            return Ok(Arc::clone(manager));
        }
        let manager = Arc::new(InferenceManager::new(
            self.client.clone(),
            None,
            None,
            None,
            None,
            None,
            Some("doc"),
        )?);
        *guard = Some(Arc::clone(&manager));
        Ok(manager)
    }

    fn unauthorized(&self, headers: &HeaderMap) -> Option<Response> {
        if self.settings.api_keys.is_empty() {
            return None;
        }
        let authorization = headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok());
        for key in &self.settings.api_keys {
            if authorization == Some(format!("Bearer {key}").as_str()) {
                return None;
            }
        }
        Some(json_response(
            StatusCode::UNAUTHORIZED,
            error_body("invalid API key", "authentication_error", None, None),
        ))
    }
}

#[expect(
    clippy::result_large_err,
    reason = "HTTP errors are ready-made axum responses"
)]
fn resolve_request_model(model: Option<&str>) -> Result<(String, PipelineMode), Response> {
    let default = default_model_alias(DEFAULT_MODEL_PREFIX);
    let model_id = match model {
        Some(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                default
            } else {
                trimmed.to_string()
            }
        }
        None => default,
    };
    match resolve_pipeline_mode(Some(&model_id), None, DEFAULT_MODEL_PREFIX) {
        Ok(mode) => Ok((model_id, mode)),
        Err(err) => Err(json_response(
            StatusCode::NOT_FOUND,
            error_body(
                err.to_string(),
                "invalid_request_error",
                Some("model"),
                Some("model_not_found"),
            ),
        )),
    }
}

fn batch_item(
    image: image::RgbImage,
    page_index: usize,
    mode: PipelineMode,
    include_headers_footers: Option<bool>,
) -> BatchInputItem {
    let mut item = BatchInputItem::new(image);
    item.page_index = Some(page_index);
    item.include_headers_footers = include_headers_footers;
    if !mode.use_layout {
        item.prompt = mode.prompt.map(ToString::to_string);
        item.prompt_type = mode.block_label.map(ToString::to_string);
    }
    item
}

#[expect(
    clippy::result_large_err,
    reason = "HTTP errors are ready-made axum responses"
)]
async fn run_pipeline(
    state: &Arc<ServerState>,
    batch: Vec<BatchInputItem>,
) -> Result<Vec<BatchOutputItem>, Response> {
    let manager = state.manager().map_err(|err| {
        json_response(
            StatusCode::BAD_GATEWAY,
            error_body(
                format!("pipeline failed: {err}"),
                "upstream_error",
                None,
                Some("pipeline_failed"),
            ),
        )
    })?;
    let permit = state
        .semaphore
        .acquire()
        .await
        .map_err(|_| crate::error::Error::runtime("pipeline semaphore closed"))
        .map_err(|err| {
            json_response(
                StatusCode::BAD_GATEWAY,
                error_body(
                    format!("pipeline failed: {err}"),
                    "upstream_error",
                    None,
                    Some("pipeline_failed"),
                ),
            )
        })?;
    let result = tokio::task::spawn_blocking(move || manager.generate(&batch))
        .await
        .map_err(|err| {
            json_response(
                StatusCode::BAD_GATEWAY,
                error_body(
                    format!("pipeline failed: {err}"),
                    "upstream_error",
                    None,
                    Some("pipeline_failed"),
                ),
            )
        })?;
    drop(permit);
    Ok(result)
}

// ---------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------

async fn health(State(_state): State<Arc<ServerState>>) -> Response {
    let default_model = default_model_alias(DEFAULT_MODEL_PREFIX);
    json_response(
        StatusCode::OK,
        json!({
            "status": "ok",
            "backend": default_model,
            "upstream": settings().openai_api_base,
            "layout_available": crate::model::layout_available()
        }),
    )
}

async fn list_models(State(state): State<Arc<ServerState>>, headers: HeaderMap) -> Response {
    if let Some(response) = state.unauthorized(&headers) {
        return response;
    }
    let default_model = default_model_alias(DEFAULT_MODEL_PREFIX);
    let data: Vec<Value> = model_aliases(DEFAULT_MODEL_PREFIX)
        .into_iter()
        .map(|(alias, _)| json!({"id": alias, "object": "model", "owned_by": default_model}))
        .collect();
    json_response(StatusCode::OK, json!({"object": "list", "data": data}))
}

fn json_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

fn extract_images_from_body(body: &Value) -> Vec<String> {
    let mut urls = Vec::new();
    let Some(messages) = body.get("messages").and_then(Value::as_array) else {
        return urls;
    };
    for message in messages.iter().rev() {
        if message.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        match message.get("content") {
            Some(Value::String(_)) => break,
            Some(Value::Array(parts)) => {
                for part in parts {
                    if part.get("type").and_then(Value::as_str) != Some("image_url") {
                        continue;
                    }
                    let Some(image_url) = part.get("image_url") else {
                        continue;
                    };
                    if image_url.as_object().is_some_and(|map| map.is_empty()) {
                        continue;
                    }
                    let url = image_url
                        .get("url")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    urls.push(url);
                }
                break;
            }
            _ => {}
        }
    }
    urls
}

enum LoadFailure {
    Source(String),
    Join(String),
}

async fn load_image_async(
    state: &Arc<ServerState>,
    data: Option<String>,
    url: Option<String>,
) -> Result<image::RgbImage, LoadFailure> {
    let settings = state.settings.clone();
    let result = tokio::task::spawn_blocking(move || {
        load_image_source(
            data.as_deref(),
            url.as_deref(),
            settings.max_image_bytes,
            settings.url_fetch_timeout,
            settings.allow_private_urls,
            settings.url_fetch_max_redirects,
            settings.allow_url_fetch,
        )
    })
    .await
    .map_err(|err| LoadFailure::Join(err.to_string()))?;
    result.map_err(|err| LoadFailure::Source(err.to_string()))
}

fn load_failure_response(failure: LoadFailure, param: &str) -> Response {
    match failure {
        LoadFailure::Source(message) => json_response(
            StatusCode::BAD_REQUEST,
            error_body(message, "invalid_request_error", Some(param), None),
        ),
        LoadFailure::Join(message) => json_response(
            StatusCode::BAD_GATEWAY,
            error_body(
                format!("pipeline failed: {message}"),
                "upstream_error",
                None,
                Some("pipeline_failed"),
            ),
        ),
    }
}

async fn chat_completions(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(response) = state.unauthorized(&headers) {
        return response;
    }
    let body: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                error_body(
                    "invalid JSON body",
                    "invalid_request_error",
                    Some("body"),
                    None,
                ),
            );
        }
    };

    let model_value = body.get("model");
    if let Some(value) = model_value
        && !value.is_null()
        && !value.is_string()
        && json_truthy(value)
    {
        let type_name = match value {
            Value::Bool(_) => "bool",
            Value::Number(number) => {
                if number.is_f64() {
                    "float"
                } else {
                    "int"
                }
            }
            Value::Array(_) => "list",
            Value::Object(_) => "dict",
            _ => "NoneType",
        };
        return json_response(
            StatusCode::NOT_FOUND,
            error_body(
                format!("'{type_name}' object has no attribute 'strip'"),
                "invalid_request_error",
                Some("model"),
                Some("model_not_found"),
            ),
        );
    }
    let model = model_value.and_then(Value::as_str);
    let (model_id, mode) = match resolve_request_model(model) {
        Ok(resolved) => resolved,
        Err(response) => return response,
    };

    let image_urls = extract_images_from_body(&body);
    if image_urls.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            error_body(
                "chat completion requires at least one image_url part",
                "invalid_request_error",
                Some("messages"),
                None,
            ),
        );
    }
    if image_urls.len() > state.settings.max_pages {
        return json_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            error_body(
                format!(
                    "too many images ({} > {})",
                    image_urls.len(),
                    state.settings.max_pages
                ),
                "invalid_request_error",
                Some("messages"),
                Some("request_too_large"),
            ),
        );
    }

    let mut images: Vec<image::RgbImage> = Vec::new();
    for url in &image_urls {
        match load_image_async(&state, None, Some(url.clone())).await {
            Ok(image) => images.push(image),
            Err(failure) => return load_failure_response(failure, "messages"),
        }
    }

    let batch: Vec<BatchInputItem> = images
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, image)| batch_item(image, index, mode, None))
        .collect();
    let results = match run_pipeline(&state, batch).await {
        Ok(results) => results,
        Err(response) => return response,
    };

    let succeeded: Vec<&BatchOutputItem> = results.iter().filter(|result| !result.error).collect();
    let failed_count = results.len() - succeeded.len();
    let total_tokens: u64 = succeeded.iter().map(|result| result.token_count).sum();

    if succeeded.is_empty() {
        return json_response(
            StatusCode::BAD_GATEWAY,
            error_body(
                "all pages failed",
                "upstream_error",
                None,
                Some("pipeline_failed"),
            ),
        );
    }
    if total_tokens == 0
        && succeeded
            .iter()
            .all(|result| result.markdown.trim().is_empty())
    {
        return json_response(
            StatusCode::BAD_GATEWAY,
            error_body(
                "upstream produced no recognitions for any page",
                "upstream_error",
                None,
                Some("empty_output"),
            ),
        );
    }

    let content = succeeded
        .iter()
        .map(|result| result.markdown.as_str())
        .collect::<Vec<_>>()
        .join(&state.settings.page_separator);
    let prompt_tokens: u64 = images
        .iter()
        .map(|image| {
            let area = (image.width() as u64).saturating_mul(image.height() as u64);
            (area / 784).max(1)
        })
        .sum();

    let mut response = Map::new();
    response.insert(
        "id".to_string(),
        json!(format!("chatcmpl-{}", super::parse::short_uuid())),
    );
    response.insert("object".to_string(), json!("chat.completion"));
    response.insert("created".to_string(), json!(unix_now()));
    response.insert("model".to_string(), json!(model_id));
    response.insert(
        "choices".to_string(),
        json!([
            {
                "index": 0,
                "message": {"role": "assistant", "content": content},
                "finish_reason": "stop"
            }
        ]),
    );
    response.insert(
        "usage".to_string(),
        json!({
            "prompt_tokens": prompt_tokens,
            "completion_tokens": total_tokens,
            "total_tokens": prompt_tokens + total_tokens
        }),
    );
    if failed_count > 0 {
        response.insert(
            "docmore".to_string(),
            json!({"pages": results.len(), "errors": failed_count}),
        );
    }
    partial_response(StatusCode::OK, Value::Object(response), failed_count > 0)
}

async fn parse_get() -> Response {
    json_response(
        StatusCode::METHOD_NOT_ALLOWED,
        error_body(
            "use POST for /v1/parse",
            "invalid_request_error",
            Some("method"),
            Some("method_not_allowed"),
        ),
    )
}

fn validation_error(message: String) -> Response {
    json_response(
        StatusCode::BAD_REQUEST,
        error_body(message, "invalid_request_error", Some("body"), None),
    )
}

fn python_repr_error(error: &serde_json::Error) -> String {
    let message = error.to_string().replace('\'', "\\'");
    format!("[{{'type': 'validation_error', 'loc': ('body',), 'msg': '{message}'}}]")
}

/// Python `repr()` of a JSON value (used for pydantic's `input` field).
fn python_value_repr(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => crate::pyutil::repr_str(text),
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(python_value_repr)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, item)| format!(
                    "{}: {}",
                    crate::pyutil::repr_str(key),
                    python_value_repr(item)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn model_attributes_error(body: &[u8]) -> Response {
    let input = match serde_json::from_slice::<Value>(body) {
        Ok(value) => python_value_repr(&value),
        Err(_) => format!(
            "b{}",
            crate::pyutil::repr_str(&String::from_utf8_lossy(body))
        ),
    };
    validation_error(format!(
        "invalid request body: [{{'type': 'model_attributes_type', 'loc': ('body',), 'msg': \
         'Input should be a valid dictionary or object to extract fields from', 'input': \
         {input}}}]"
    ))
}

fn json_body_error(body: &[u8], serde_error: &serde_json::Error) -> Response {
    if let Some(error) = super::pyjson::first_error(body) {
        return validation_error(format!(
            "invalid request body: [{{'type': 'json_invalid', 'loc': ('body', {}), 'msg': \
             'JSON decode error', 'input': {{}}, 'ctx': {{'error': {}}}}}]",
            error.pos,
            crate::pyutil::repr_str(error.msg)
        ));
    }
    validation_error(format!(
        "invalid request body: {}",
        python_repr_error(serde_error)
    ))
}

fn validate_content(content: &[ContentBlock]) -> Option<Response> {
    for (index, block) in content.iter().enumerate() {
        if !matches!(block.kind.as_str(), "text" | "image" | "file") {
            return Some(validation_error(format!(
                "invalid request body: [{{'type': 'literal_error', 'loc': ('body', 'content', \
                 {index}, 'type'), 'msg': \"Input should be 'text', 'image' or 'file'\", \
                 'input': {}, 'ctx': {{'expected': {}}}}}]",
                crate::pyutil::repr_str(&block.kind),
                crate::pyutil::repr_str("'text', 'image' or 'file'")
            )));
        }
        if let Some(source) = block.source.as_ref()
            && !matches!(source.kind.as_str(), "base64" | "url")
        {
            return Some(validation_error(format!(
                "invalid request body: [{{'type': 'literal_error', 'loc': ('body', 'content', \
                     {index}, 'source', 'type'), 'msg': \"Input should be 'base64' or 'url'\", \
                     'input': {}, 'ctx': {{'expected': {}}}}}]",
                crate::pyutil::repr_str(&source.kind),
                crate::pyutil::repr_str("'base64' or 'url'")
            )));
        }
    }
    None
}

async fn parse_endpoint(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(response) = state.unauthorized(&headers) {
        return response;
    }
    // FastAPI hands the decoded body to pydantic, which rejects any JSON value
    // that is not an object before field validation. serde would otherwise
    // accept an array as a struct's positional form (all fields defaulted).
    if serde_json::from_slice::<Value>(&body)
        .ok()
        .is_some_and(|value| !value.is_object())
    {
        return model_attributes_error(&body);
    }
    let request: ParseRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(err) => return json_body_error(&body, &err),
    };
    if let Some(response) = validate_content(&request.content) {
        return response;
    }
    if let Some(messages) = request.messages.as_ref()
        && let Some((index, message)) = messages
            .iter()
            .enumerate()
            .find(|(_, message)| !message.is_object())
    {
        return validation_error(format!(
            "invalid request body: [{{'type': 'dict_type', 'loc': ('body', 'messages', \
                 {index}), 'msg': 'Input should be a valid dictionary', 'input': {}}}]",
            python_value_repr(message)
        ));
    }

    let (model_id, mode) = match resolve_request_model(Some(&request.model)) {
        Ok(resolved) => resolved,
        Err(response) => return response,
    };

    if request.stream {
        return json_response(
            StatusCode::BAD_REQUEST,
            error_body(
                "streaming is not supported",
                "invalid_request_error",
                Some("stream"),
                Some("streaming_not_supported"),
            ),
        );
    }

    let options = &request.options;
    if options.output_format != "markdown" {
        return unsupported_option(
            "options.output_format",
            format!(
                "unsupported output_format: {}",
                crate::pyutil::repr_str(&options.output_format)
            ),
        );
    }
    if options.table_format != "html" {
        return unsupported_option(
            "options.table_format",
            format!(
                "unsupported table_format: {}",
                crate::pyutil::repr_str(&options.table_format)
            ),
        );
    }
    if options.language != "auto" {
        return unsupported_option(
            "options.language",
            format!(
                "unsupported language: {}",
                crate::pyutil::repr_str(&options.language)
            ),
        );
    }
    if options.include_lines {
        return unsupported_option(
            "options.include_lines",
            "line-level structure is not available",
        );
    }
    if request.response_schema.is_some() {
        return unsupported_option("response_schema", "response_schema is not supported");
    }

    let mut option_warnings: Vec<String> = Vec::new();
    if request
        .ocr_options
        .as_ref()
        .is_some_and(|options| !options.is_empty())
    {
        option_warnings
            .push("ocr_options is a legacy field and is ignored; use options instead".to_string());
    }

    let mut sources: Vec<(Option<String>, Option<String>)> = Vec::new();
    for block in &request.content {
        if block.kind == "image"
            && let Some(source) = block.source.as_ref()
        {
            let data = if source.kind == "base64" {
                source.data.clone()
            } else {
                None
            };
            let url = if source.kind == "url" {
                source.url.clone()
            } else {
                None
            };
            sources.push((data, url));
        }
    }

    if sources.is_empty()
        && let Some(messages) = request.messages.as_ref()
    {
        for message in messages {
            if message.get("role").and_then(Value::as_str) != Some("user") {
                continue;
            }
            if let Some(parts) = message.get("content").and_then(Value::as_array) {
                for part in parts {
                    if part.get("type").and_then(Value::as_str) == Some("image_url") {
                        if let Some(image_url) = part.get("image_url") {
                            if image_url.as_object().is_some_and(|map| map.is_empty()) {
                                continue;
                            }
                            let url = image_url
                                .get("url")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            sources.push((None, Some(url)));
                        }
                        break;
                    }
                }
            }
        }
    }

    if sources.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            error_body(
                "no image content found; provide image blocks with base64 or url source",
                "missing_content",
                Some("content"),
                Some("missing_content"),
            ),
        );
    }
    if sources.len() > state.settings.max_pages {
        return json_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            error_body(
                format!(
                    "too many images ({} > {})",
                    sources.len(),
                    state.settings.max_pages
                ),
                "invalid_request_error",
                Some("content"),
                Some("request_too_large"),
            ),
        );
    }

    let mut images: Vec<image::RgbImage> = Vec::new();
    for (data, url) in sources {
        match load_image_async(&state, data, url).await {
            Ok(image) => images.push(image),
            Err(failure) => return load_failure_response(failure, "content"),
        }
    }

    let mut page_numbers: Option<Vec<usize>> = None;
    if let Some(pages) = options.pages.as_ref().filter(|pages| !pages.is_empty()) {
        let parsed = match parse_range_str(pages) {
            Ok(parsed) => parsed,
            Err(_) => {
                return unsupported_option(
                    "options.pages",
                    format!("invalid page range: {}", crate::pyutil::repr_str(pages)),
                );
            }
        };
        if parsed.is_empty() || parsed.iter().any(|page| *page < 1 || *page > images.len()) {
            return unsupported_option(
                "options.pages",
                format!(
                    "page range out of bounds: {}",
                    crate::pyutil::repr_str(pages)
                ),
            );
        }
        page_numbers = Some(parsed);
    }

    let selected: Vec<(usize, image::RgbImage)> = images
        .into_iter()
        .enumerate()
        .filter(|(page_idx, _)| {
            page_numbers
                .as_ref()
                .is_none_or(|pages| pages.contains(&(page_idx + 1)))
        })
        .collect();
    if selected.is_empty() {
        return unsupported_option("options.pages", "page selection is empty");
    }

    let selected_indices: Vec<usize> = selected.iter().map(|(index, _)| *index).collect();
    let batch: Vec<BatchInputItem> = selected
        .into_iter()
        .map(|(page_idx, image)| {
            batch_item(image, page_idx, mode, Some(options.include_headers_footers))
        })
        .collect();

    let results = match run_pipeline(&state, batch).await {
        Ok(results) => results,
        Err(response) => return response,
    };

    let total_results = results.len();
    let mut succeeded: Vec<BatchOutputItem> = Vec::new();
    let mut succeeded_indices: Vec<usize> = Vec::new();
    for (index, result) in selected_indices.iter().copied().zip(results) {
        if !result.error {
            succeeded_indices.push(index);
            succeeded.push(result);
        }
    }
    let failed_count = total_results - succeeded.len();

    if failed_count == total_results {
        return json_response(
            StatusCode::BAD_GATEWAY,
            error_body(
                "all pages failed",
                "upstream_error",
                None,
                Some("pipeline_failed"),
            ),
        );
    }
    let total_tokens: u64 = succeeded.iter().map(|result| result.token_count).sum();
    if total_tokens == 0
        && succeeded
            .iter()
            .all(|result| result.markdown.trim().is_empty())
    {
        return json_response(
            StatusCode::BAD_GATEWAY,
            error_body(
                "upstream produced no recognitions for any page",
                "upstream_error",
                None,
                Some("empty_output"),
            ),
        );
    }

    let mut parse_result = build_parse_result(
        &succeeded,
        &model_id,
        options.include_images,
        options.include_bounding_boxes,
        Some(&succeeded_indices),
    );
    if !option_warnings.is_empty()
        && let Some(warnings) = parse_result
            .get_mut("warnings")
            .and_then(Value::as_array_mut)
    {
        for warning in option_warnings {
            warnings.push(json!(warning));
        }
    }

    partial_response(StatusCode::OK, parse_result, failed_count > 0)
}

async fn method_not_allowed() -> Response {
    json_response(
        StatusCode::METHOD_NOT_ALLOWED,
        error_body("Method Not Allowed", "invalid_request_error", None, None),
    )
}

async fn not_found() -> Response {
    json_response(
        StatusCode::NOT_FOUND,
        error_body("Not Found", "invalid_request_error", None, None),
    )
}

/// Build the axum application.
pub fn create_app(serve_settings: ServeSettings, client: Option<VLMClient>) -> Router {
    let state = Arc::new(ServerState::new(serve_settings, client));
    Router::new()
        .route("/health", get(health))
        .route("/models", get(list_models))
        .route("/v1/models", get(list_models))
        .route("/parse", get(parse_get).post(parse_endpoint))
        .route("/v1/parse", get(parse_get).post(parse_endpoint))
        .route("/chat/completions", post(chat_completions))
        .route("/v1/chat/completions", post(chat_completions))
        .method_not_allowed_fallback(method_not_allowed)
        .fallback(not_found)
        .with_state(state)
}

/// Serve until the process is interrupted.
pub async fn serve(serve_settings: ServeSettings) -> crate::error::Result<()> {
    let host = serve_settings.host.clone();
    let port = serve_settings.port;
    let app = create_app(serve_settings, None);
    let listener = tokio::net::TcpListener::bind((host.as_str(), port))
        .await
        .map_err(|err| crate::error::Error::runtime(err.to_string()))?;
    eprintln!("INFO:     Uvicorn running on http://{host}:{port} (Press CTRL+C to quit)");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .map_err(|err| crate::error::Error::runtime(err.to_string()))
}
