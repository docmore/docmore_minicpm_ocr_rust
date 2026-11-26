//! Request models for `/v1/parse`, mirroring the pydantic schemas.
//!
//! Unknown JSON fields are ignored (pydantic default), literal fields are
//! validated by the router, and `model` defaults to `minicpm-ocr-doc`.

use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

use crate::mode::{DEFAULT_MODEL_PREFIX, default_model_alias};

fn default_model() -> String {
    default_model_alias(DEFAULT_MODEL_PREFIX)
}

/// Pydantic's lax boolean parsing: `true/false`, `0/1` (also `0.0/1.0`) and
/// `"0"`, `"1"`, `"on"`, `"off"`, `"t"`, `"f"`, `"true"`, `"false"`, `"y"`,
/// `"n"`, `"yes"`, `"no"` (case-insensitive).
fn lax_bool<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    let invalid = || D::Error::custom("Input should be a valid boolean");
    match Value::deserialize(deserializer)? {
        Value::Bool(value) => Ok(value),
        Value::Number(number) => {
            if number.as_i64() == Some(1) || number.as_f64() == Some(1.0) {
                Ok(true)
            } else if number.as_i64() == Some(0) || number.as_f64() == Some(0.0) {
                Ok(false)
            } else {
                Err(invalid())
            }
        }
        Value::String(text) => match text.to_ascii_lowercase().as_str() {
            "1" | "on" | "t" | "true" | "y" | "yes" => Ok(true),
            "0" | "off" | "f" | "false" | "n" | "no" => Ok(false),
            _ => Err(invalid()),
        },
        _ => Err(invalid()),
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ImageSource {
    #[serde(rename = "type")]
    pub kind: String,
    pub data: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ContentBlock {
    #[serde(rename = "type")]
    pub kind: String,
    pub text: Option<String>,
    pub source: Option<ImageSource>,
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ParseOptions {
    pub output_format: String,
    #[serde(deserialize_with = "lax_bool")]
    pub include_bounding_boxes: bool,
    #[serde(deserialize_with = "lax_bool")]
    pub include_lines: bool,
    #[serde(deserialize_with = "lax_bool")]
    pub include_images: bool,
    pub language: String,
    pub pages: Option<String>,
    pub table_format: String,
    #[serde(deserialize_with = "lax_bool")]
    pub include_headers_footers: bool,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            output_format: "markdown".to_string(),
            include_bounding_boxes: true,
            include_lines: false,
            include_images: true,
            language: "auto".to_string(),
            pages: None,
            table_format: "html".to_string(),
            include_headers_footers: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ParseRequest {
    pub model: String,
    pub content: Vec<ContentBlock>,
    pub options: ParseOptions,
    #[serde(deserialize_with = "lax_bool")]
    pub stream: bool,
    pub response_schema: Option<Map<String, Value>>,
    pub messages: Option<Vec<Value>>,
    pub ocr_options: Option<Map<String, Value>>,
}

impl Default for ParseRequest {
    fn default() -> Self {
        Self {
            model: default_model(),
            content: Vec::new(),
            options: ParseOptions::default(),
            stream: false,
            response_schema: None,
            messages: None,
            ocr_options: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pydantic_lax_booleans() {
        for (json, expected) in [
            ("true", true),
            ("false", false),
            ("1", true),
            ("0", false),
            ("0.0", false),
            ("1.0", true),
            ("\"yes\"", true),
            ("\"OFF\"", false),
            ("\"true\"", true),
            ("\"n\"", false),
        ] {
            let request: ParseRequest =
                serde_json::from_str(&format!("{{\"stream\": {json}}}")).unwrap();
            assert_eq!(request.stream, expected, "stream={json}");
        }
        let request: ParseRequest =
            serde_json::from_str("{\"options\": {\"include_images\": \"no\"}}").unwrap();
        assert!(!request.options.include_images);
        assert!(serde_json::from_str::<ParseRequest>("{\"stream\": 2}").is_err());
        assert!(serde_json::from_str::<ParseRequest>("{\"stream\": null}").is_err());
    }
}
