//! Package-wide runtime settings.
//!
//! Mirrors `docmore.minicpm_ocr.settings`: defaults can be overridden through
//! the process environment, a `local.env` file (machine-local overrides) or a
//! `.env` file, loaded relative to the current working directory. Precedence:
//! process environment > `local.env` > `.env` > built-in defaults.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Server environment prefix (`MINICPM_OCR_SERVER_`).
pub const SERVER_ENV_PREFIX: &str = "MINICPM_OCR_SERVER_";

/// Project root used to resolve bundled/model paths.
///
/// The Python package resolves this from `settings.py`'s location. The Rust
/// build keeps the same idea: the crate's manifest directory when built from
/// source, overridable with `DOCMORE_MINICPM_OCR_BASE_DIR`.
pub fn base_dir() -> PathBuf {
    if let Some(value) = std::env::var_os("DOCMORE_MINICPM_OCR_BASE_DIR")
        && !value.is_empty()
    {
        return PathBuf::from(value);
    }
    if let Some(manifest) = option_env!("CARGO_MANIFEST_DIR") {
        return PathBuf::from(manifest);
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Directories searched for the PP-DocLayoutV3 ONNX model, in order.
pub fn layout_model_candidates() -> Vec<PathBuf> {
    let root = base_dir();
    vec![
        root.join("models").join("PP-DocLayoutV3-onnx"),
        root.parent()
            .unwrap_or(Path::new("."))
            .join("docmore_paddleocr_vl")
            .join("models")
            .join("PP-DocLayoutV3-onnx"),
        root.parent()
            .unwrap_or(Path::new("."))
            .join("docmore_glmocr")
            .join("models")
            .join("PP-DocLayoutV3-onnx"),
    ]
}

/// First existing PP-DocLayoutV3 model directory, else the project-local path.
pub fn default_layout_model_dir() -> String {
    for candidate in layout_model_candidates() {
        if candidate.join("inference.onnx").is_file() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    layout_model_candidates()[0].to_string_lossy().into_owned()
}

/// Parsed `.env`-style file. Values keep their text; comments and optional
/// quotes are handled the way python-dotenv handles common cases.
fn parse_dotenv(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let Some((raw_key, raw_value)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        if key.is_empty() {
            continue;
        }
        let mut value = raw_value.trim().to_string();
        if value.len() >= 2 {
            let quoted = (value.starts_with('"') && value.ends_with('"'))
                || (value.starts_with('\'') && value.ends_with('\''));
            if quoted {
                let quote = value.chars().next().unwrap_or('"');
                value = value[1..value.len() - 1].to_string();
                if quote == '"' {
                    value = value
                        .replace("\\n", "\n")
                        .replace("\\r", "\r")
                        .replace("\\t", "\t")
                        .replace("\\\"", "\"")
                        .replace("\\\\", "\\");
                }
                out.insert(key.to_string(), value);
                continue;
            }
        }
        // Unquoted values: drop an inline comment introduced by whitespace + '#'.
        if let Some(idx) = value.find(" #") {
            value.truncate(idx);
            value = value.trim_end().to_string();
        } else if let Some(idx) = value.find("\t#") {
            value.truncate(idx);
            value = value.trim_end().to_string();
        }
        out.insert(key.to_string(), value);
    }
    out
}

fn read_dotenv(name: &str) -> HashMap<String, String> {
    std::fs::read_to_string(name)
        .map(|text| parse_dotenv(&text))
        .unwrap_or_default()
}

/// Environment view used by settings readers.
#[derive(Debug, Clone, Default)]
pub struct EnvMap {
    values: HashMap<String, String>,
}

impl EnvMap {
    /// Load `.env`, then `local.env` on top, then the real environment last.
    pub fn load(files: &[&str]) -> Self {
        let mut values = HashMap::new();
        for file in files {
            values.extend(read_dotenv(file));
        }
        for (key, value) in std::env::vars() {
            values.insert(key, value);
        }
        Self { values }
    }

    /// Load only `local.env` plus the real environment (server settings).
    pub fn load_local() -> Self {
        Self::load(&["local.env"])
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    pub fn get_nonempty(&self, key: &str) -> Option<&str> {
        self.get(key).filter(|value| !value.is_empty())
    }

    pub fn bool(&self, key: &str, default: bool) -> bool {
        match self.get(key).map(str::trim) {
            Some(value) if !value.is_empty() => match value.to_ascii_lowercase().as_str() {
                "1" | "true" | "t" | "yes" | "y" | "on" => true,
                "0" | "false" | "f" | "no" | "n" | "off" => false,
                _ => default,
            },
            _ => default,
        }
    }

    pub fn i64(&self, key: &str, default: i64) -> i64 {
        self.get(key)
            .and_then(|value| value.trim().parse::<i64>().ok())
            .unwrap_or(default)
    }

    pub fn usize(&self, key: &str, default: usize) -> usize {
        self.get(key)
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(default)
    }

    pub fn f64(&self, key: &str, default: f64) -> f64 {
        self.get(key)
            .and_then(|value| value.trim().parse::<f64>().ok())
            .unwrap_or(default)
    }

    pub fn string(&self, key: &str, default: &str) -> String {
        self.get(key)
            .map(ToString::to_string)
            .unwrap_or_else(|| default.to_string())
    }

    pub fn list(&self, key: &str, default: Vec<String>) -> Vec<String> {
        let Some(value) = self.get(key) else {
            return default;
        };
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return default;
        }
        if trimmed.starts_with('[') {
            if let Ok(parsed) = serde_json::from_str::<Vec<String>>(trimmed) {
                return parsed;
            }
            return default;
        }
        trimmed
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(ToString::to_string)
            .collect()
    }

    pub fn pair_f64(&self, key: &str, default: (f64, f64)) -> (f64, f64) {
        let Some(value) = self.get(key) else {
            return default;
        };
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return default;
        }
        if trimmed.starts_with('[') {
            if let Ok(parsed) = serde_json::from_str::<Vec<f64>>(trimmed)
                && parsed.len() == 2
            {
                return (parsed[0], parsed[1]);
            }
            return default;
        }
        let parts: Vec<f64> = trimmed
            .split(',')
            .filter_map(|item| item.trim().parse::<f64>().ok())
            .collect();
        if parts.len() == 2 {
            (parts[0], parts[1])
        } else {
            default
        }
    }
}

/// Pipeline configuration, mirroring the Python `settings` singleton.
#[derive(Debug, Clone)]
pub struct Settings {
    pub base_dir: String,
    pub image_dpi: i64,
    pub min_pdf_image_dim: u32,
    pub min_image_dim: u32,

    pub openai_api_key: String,
    pub openai_api_base: String,
    pub openai_model_name: String,
    pub max_output_tokens: u32,
    pub temperature: f64,
    pub top_p: f64,
    pub image_format: String,
    pub max_retries: u32,
    pub max_workers: usize,
    pub timeout: f64,

    pub pipeline_mode: String,

    pub use_layout_detection: bool,
    pub layout_model_dir: String,
    pub layout_target_size: u32,
    pub layout_threshold: f64,
    pub layout_nms: bool,
    pub layout_unclip_ratio: (f64, f64),
    pub layout_provider: String,

    pub include_headers_footers: bool,
    pub use_seal_recognition: bool,
    pub use_chart_recognition: bool,
    pub show_formula_number: bool,
    pub prettify_markdown: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            base_dir: base_dir().to_string_lossy().into_owned(),
            image_dpi: 200,
            min_pdf_image_dim: 1024,
            min_image_dim: 1536,
            openai_api_key: String::new(),
            openai_api_base: "http://127.0.0.1:18016/v1".to_string(),
            openai_model_name: "minicpm-ocr-doc".to_string(),
            max_output_tokens: 8192,
            temperature: 0.0,
            top_p: 1.0,
            image_format: "PNG".to_string(),
            max_retries: 3,
            max_workers: 8,
            timeout: 300.0,
            pipeline_mode: String::new(),
            use_layout_detection: true,
            layout_model_dir: default_layout_model_dir(),
            layout_target_size: 800,
            layout_threshold: 0.3,
            layout_nms: true,
            layout_unclip_ratio: (1.0, 1.0),
            layout_provider: "auto".to_string(),
            include_headers_footers: false,
            use_seal_recognition: true,
            use_chart_recognition: true,
            show_formula_number: true,
            prettify_markdown: false,
        }
    }
}

impl Settings {
    /// Build settings from `.env`, `local.env` and the environment.
    pub fn from_env() -> Self {
        let env = EnvMap::load(&[".env", "local.env"]);
        let defaults = Settings::default();
        let layout_model_dir = {
            let value = env
                .get("LAYOUT_MODEL_DIR")
                .map(ToString::to_string)
                .unwrap_or_else(|| defaults.layout_model_dir.clone());
            if value.is_empty() {
                default_layout_model_dir()
            } else {
                value
            }
        };
        Settings {
            base_dir: env.string("BASE_DIR", &defaults.base_dir),
            image_dpi: env.i64("IMAGE_DPI", defaults.image_dpi),
            min_pdf_image_dim: env.usize("MIN_PDF_IMAGE_DIM", defaults.min_pdf_image_dim as usize)
                as u32,
            min_image_dim: env.usize("MIN_IMAGE_DIM", defaults.min_image_dim as usize) as u32,
            openai_api_key: env.string("OPENAI_API_KEY", &defaults.openai_api_key),
            openai_api_base: env.string("OPENAI_API_BASE", &defaults.openai_api_base),
            openai_model_name: env.string("OPENAI_MODEL_NAME", &defaults.openai_model_name),
            max_output_tokens: env.usize("MAX_OUTPUT_TOKENS", defaults.max_output_tokens as usize)
                as u32,
            temperature: env.f64("TEMPERATURE", defaults.temperature),
            top_p: env.f64("TOP_P", defaults.top_p),
            image_format: env.string("IMAGE_FORMAT", &defaults.image_format),
            max_retries: env.usize("MAX_RETRIES", defaults.max_retries as usize) as u32,
            max_workers: env.usize("MAX_WORKERS", defaults.max_workers),
            timeout: env.f64("TIMEOUT", defaults.timeout),
            pipeline_mode: env.string("PIPELINE_MODE", &defaults.pipeline_mode),
            use_layout_detection: env.bool("USE_LAYOUT_DETECTION", defaults.use_layout_detection),
            layout_model_dir,
            layout_target_size: env
                .usize("LAYOUT_TARGET_SIZE", defaults.layout_target_size as usize)
                as u32,
            layout_threshold: env.f64("LAYOUT_THRESHOLD", defaults.layout_threshold),
            layout_nms: env.bool("LAYOUT_NMS", defaults.layout_nms),
            layout_unclip_ratio: env.pair_f64("LAYOUT_UNCLIP_RATIO", defaults.layout_unclip_ratio),
            layout_provider: env.string("LAYOUT_PROVIDER", &defaults.layout_provider),
            include_headers_footers: env
                .bool("INCLUDE_HEADERS_FOOTERS", defaults.include_headers_footers),
            use_seal_recognition: env.bool("USE_SEAL_RECOGNITION", defaults.use_seal_recognition),
            use_chart_recognition: env
                .bool("USE_CHART_RECOGNITION", defaults.use_chart_recognition),
            show_formula_number: env.bool("SHOW_FORMULA_NUMBER", defaults.show_formula_number),
            prettify_markdown: env.bool("PRETTIFY_MARKDOWN", defaults.prettify_markdown),
        }
    }
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();

/// Process-wide settings singleton (loaded once, like the Python module).
pub fn settings() -> &'static Settings {
    SETTINGS.get_or_init(Settings::from_env)
}

/// Server-specific settings, mirroring `server/config.py`.
#[derive(Debug, Clone)]
pub struct ServeSettings {
    pub host: String,
    pub port: u16,
    pub api_keys: Vec<String>,
    pub max_pages: usize,
    pub max_image_bytes: usize,
    pub max_concurrent: usize,
    pub page_separator: String,
    pub allow_url_fetch: bool,
    pub allow_private_urls: bool,
    pub url_fetch_timeout: f64,
    pub url_fetch_max_redirects: usize,
}

impl Default for ServeSettings {
    fn default() -> Self {
        Self {
            host: "0.0.0.0".to_string(),
            port: 18900,
            api_keys: Vec::new(),
            max_pages: 32,
            max_image_bytes: 25 * 1024 * 1024,
            max_concurrent: 4,
            page_separator: "\n\n".to_string(),
            allow_url_fetch: true,
            allow_private_urls: false,
            url_fetch_timeout: 30.0,
            url_fetch_max_redirects: 5,
        }
    }
}

impl ServeSettings {
    /// Build from `local.env` plus the process environment, with the server
    /// prefix applied to every key.
    pub fn from_env() -> Self {
        let env = EnvMap::load_local();
        let defaults = ServeSettings::default();
        let get = |name: &str| env.get(&format!("{SERVER_ENV_PREFIX}{name}"));
        let bool_of =
            |name: &str, default: bool| env.bool(&format!("{SERVER_ENV_PREFIX}{name}"), default);
        let usize_of =
            |name: &str, default: usize| env.usize(&format!("{SERVER_ENV_PREFIX}{name}"), default);
        let f64_of =
            |name: &str, default: f64| env.f64(&format!("{SERVER_ENV_PREFIX}{name}"), default);
        ServeSettings {
            host: get("HOST").unwrap_or(&defaults.host).to_string(),
            port: get("PORT")
                .and_then(|value| value.trim().parse::<u16>().ok())
                .unwrap_or(defaults.port),
            api_keys: env.list(&format!("{SERVER_ENV_PREFIX}API_KEYS"), defaults.api_keys),
            max_pages: usize_of("MAX_PAGES", defaults.max_pages),
            max_image_bytes: usize_of("MAX_IMAGE_BYTES", defaults.max_image_bytes),
            max_concurrent: usize_of("MAX_CONCURRENT", defaults.max_concurrent),
            page_separator: get("PAGE_SEPARATOR")
                .unwrap_or(&defaults.page_separator)
                .to_string(),
            allow_url_fetch: bool_of("ALLOW_URL_FETCH", defaults.allow_url_fetch),
            allow_private_urls: bool_of("ALLOW_PRIVATE_URLS", defaults.allow_private_urls),
            url_fetch_timeout: f64_of("URL_FETCH_TIMEOUT", defaults.url_fetch_timeout),
            url_fetch_max_redirects: usize_of(
                "URL_FETCH_MAX_REDIRECTS",
                defaults.url_fetch_max_redirects,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotenv_quotes_and_comments() {
        let map = parse_dotenv("A=1\nB=\"x y\"\nC=value # note\n#D=4\n");
        assert_eq!(map["A"], "1");
        assert_eq!(map["B"], "x y");
        assert_eq!(map["C"], "value");
        assert!(!map.contains_key("D"));
    }

    #[test]
    fn env_map_bool_and_list() {
        let mut values = HashMap::new();
        values.insert("B".to_string(), "yes".to_string());
        values.insert("L".to_string(), "[\"a\", \"b\"]".to_string());
        let env = EnvMap { values };
        assert!(env.bool("B", false));
        assert_eq!(env.list("L", vec![]), vec!["a", "b"]);
    }
}
