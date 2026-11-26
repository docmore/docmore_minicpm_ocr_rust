//! OpenAI-compatible client for the MiniCPM-OCR endpoint.
//!
//! Each request is one cropped layout region plus its task prompt (image
//! first, then text). Sampling is greedy; empty output, degenerate repetition
//! and transient HTTP errors are retried with an escalating temperature.

use std::io::Cursor;
use std::time::Duration;

use base64::Engine;
use image::{ImageFormat, RgbImage};
use reqwest::blocking::Client;
use serde_json::{Value, json};

use crate::model::util::detect_repeat_token;
use crate::prompts::TASK_PROMPTS_TEXT;
use crate::schema::GenerationResult;
use crate::settings::{Settings, settings};

/// Append `/v1` when the base URL is a bare server root.
pub fn normalize_base_url(base_url: &str) -> String {
    let mut base = base_url.trim_end_matches('/').to_string();
    let path = match base.find("://") {
        Some(scheme_end) => {
            let after = &base[scheme_end + 3..];
            match after.find('/') {
                Some(idx) => &after[idx..],
                None => "",
            }
        }
        None => match base.find('/') {
            Some(idx) => &base[idx..],
            None => "",
        },
    };
    if path.is_empty() {
        base.push_str("/v1");
    }
    base
}

fn mime_for_format(format: &str) -> &'static str {
    match format.to_ascii_uppercase().as_str() {
        "PNG" => "image/png",
        "JPEG" | "JPG" => "image/jpeg",
        "GIF" => "image/gif",
        "BMP" => "image/bmp",
        "TIFF" => "image/tiff",
        "WEBP" => "image/webp",
        _ => "application/octet-stream",
    }
}

fn encode_image(image: &RgbImage, format: &str) -> Result<Vec<u8>, String> {
    let mut buffer = Cursor::new(Vec::new());
    let normalized = format.to_ascii_uppercase();
    match normalized.as_str() {
        "PNG" => image
            .write_to(&mut buffer, ImageFormat::Png)
            .map_err(|err| err.to_string())?,
        "JPEG" | "JPG" => {
            let mut encoder = image::codecs::jpeg::JpegEncoder::new(&mut buffer);
            encoder
                .encode(
                    image.as_raw(),
                    image.width(),
                    image.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(|err| err.to_string())?;
        }
        other => {
            return Err(format!("unsupported image format: {other}"));
        }
    }
    Ok(buffer.into_inner())
}

fn data_url(image: &RgbImage, format: &str) -> Result<String, String> {
    let bytes = encode_image(image, format)?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(format!("data:{};base64,{encoded}", mime_for_format(format)))
}

/// Thin wrapper over the OpenAI chat-completions endpoint.
#[derive(Debug, Clone)]
pub struct VLMClient {
    pub api_key: String,
    pub base_url: String,
    pub model_name: String,
    pub max_output_tokens: u32,
    pub temperature: f64,
    pub top_p: f64,
    pub max_retries: u32,
    pub timeout: f64,
    client: Client,
}

impl VLMClient {
    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors the reference implementation's parameter list"
    )]
    pub fn new(
        api_key: Option<String>,
        base_url: Option<String>,
        model_name: Option<String>,
        max_output_tokens: Option<u32>,
        temperature: Option<f64>,
        top_p: Option<f64>,
        max_retries: Option<u32>,
        timeout: Option<f64>,
    ) -> Self {
        Self::with_settings(
            settings(),
            api_key,
            base_url,
            model_name,
            max_output_tokens,
            temperature,
            top_p,
            max_retries,
            timeout,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors the reference implementation's parameter list"
    )]
    pub fn with_settings(
        current: &Settings,
        api_key: Option<String>,
        base_url: Option<String>,
        model_name: Option<String>,
        max_output_tokens: Option<u32>,
        temperature: Option<f64>,
        top_p: Option<f64>,
        max_retries: Option<u32>,
        timeout: Option<f64>,
    ) -> Self {
        let api_key = api_key.unwrap_or_else(|| current.openai_api_key.clone());
        let base_url =
            normalize_base_url(&base_url.unwrap_or_else(|| current.openai_api_base.clone()));
        let model_name = model_name.unwrap_or_else(|| current.openai_model_name.clone());
        let max_output_tokens = match max_output_tokens {
            Some(value) if value > 0 => value,
            _ => current.max_output_tokens,
        };
        let temperature = temperature.unwrap_or(current.temperature);
        let top_p = top_p.unwrap_or(current.top_p);
        let max_retries = max_retries.unwrap_or(current.max_retries);
        let timeout = timeout.unwrap_or(current.timeout);
        let client = Client::builder()
            .timeout(Duration::from_secs_f64(timeout.max(0.001)))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            api_key,
            base_url,
            model_name,
            max_output_tokens,
            temperature,
            top_p,
            max_retries,
            timeout,
            client,
        }
    }

    fn request_once(
        &self,
        image: &RgbImage,
        prompt: &str,
        temperature: f64,
        top_p: f64,
    ) -> Result<GenerationResult, String> {
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let image_url = data_url(image, &settings().image_format)?;
        let body = json!({
            "model": self.model_name,
            "messages": [
                {
                    "role": "user",
                    "content": [
                        {"type": "image_url", "image_url": {"url": image_url}},
                        {"type": "text", "text": prompt}
                    ]
                }
            ],
            "max_tokens": self.max_output_tokens,
            "temperature": temperature,
            "top_p": top_p
        });
        let key = if self.api_key.is_empty() {
            "EMPTY"
        } else {
            self.api_key.as_str()
        };
        let response = self
            .client
            .post(&url)
            .header("Authorization", format!("Bearer {key}"))
            .json(&body)
            .send()
            .map_err(|err| err.to_string())?;
        let status = response.status();
        let value: Value = response.json().map_err(|err| {
            if status.is_success() {
                err.to_string()
            } else {
                format!("HTTP {status}: {err}")
            }
        })?;
        if !status.is_success() {
            return Err(format!("HTTP {status}: {value}"));
        }
        let choices = value
            .get("choices")
            .and_then(Value::as_array)
            .ok_or_else(|| "response has no choices".to_string())?;
        let first = choices
            .first()
            .ok_or_else(|| "response has no choices".to_string())?;
        let raw = first
            .get("message")
            .and_then(|message| message.get("content"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let token_count = value
            .get("usage")
            .and_then(|usage| usage.get("completion_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        Ok(GenerationResult::ok(raw, token_count))
    }

    /// Run one region-recognition completion.
    pub fn complete(&self, image: &RgbImage, prompt: Option<&str>) -> GenerationResult {
        let user_prompt = prompt.unwrap_or(TASK_PROMPTS_TEXT);
        for attempt in 0..=self.max_retries {
            let temperature = (self.temperature + 0.2 * attempt as f64).min(0.8);
            let top_p = if attempt == 0 { self.top_p } else { 0.95 };
            match self.request_once(image, user_prompt, temperature, top_p) {
                Ok(result) => {
                    if result.raw.trim().is_empty() {
                        continue;
                    }
                    if detect_repeat_token(&result.raw, 4, 500, 3.0) {
                        continue;
                    }
                    return result;
                }
                Err(err) => {
                    if attempt >= self.max_retries {
                        println!(
                            "[minicpm-ocr] completion failed after {} tries: {err}",
                            attempt + 1
                        );
                        return GenerationResult::failed();
                    }
                }
            }
        }
        GenerationResult::failed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_normalization() {
        assert_eq!(
            normalize_base_url("http://127.0.0.1:18016"),
            "http://127.0.0.1:18016/v1"
        );
        assert_eq!(
            normalize_base_url("http://127.0.0.1:18016/v1"),
            "http://127.0.0.1:18016/v1"
        );
        assert_eq!(
            normalize_base_url("http://host/proxy/v1/"),
            "http://host/proxy/v1"
        );
    }
}
