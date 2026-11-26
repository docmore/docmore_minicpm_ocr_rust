//! Pipeline-mode resolution for the six MiniCPM-OCR model aliases.
//!
//! `minicpm-ocr-doc` runs the full layout + VLM pipeline; the other five
//! aliases treat the whole page as one block and force a task prompt.

use crate::error::{Error, Result};
use crate::pyutil::{repr_list, repr_str};

/// A pipeline configuration resolved from a model alias.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipelineMode {
    pub name: &'static str,
    pub block_label: Option<&'static str>,
    pub use_layout: bool,
    pub prompt: Option<&'static str>,
}

pub const DOC: PipelineMode = PipelineMode {
    name: "doc",
    block_label: None,
    use_layout: true,
    prompt: None,
};
pub const TABLE: PipelineMode = PipelineMode {
    name: "table",
    block_label: Some("table"),
    use_layout: false,
    prompt: Some("Table Recognition:"),
};
pub const TEXT: PipelineMode = PipelineMode {
    name: "text",
    block_label: Some("text"),
    use_layout: false,
    prompt: Some("Text Recognition:"),
};
pub const FORMULA: PipelineMode = PipelineMode {
    name: "formula",
    block_label: Some("display_formula"),
    use_layout: false,
    prompt: Some("Formula Recognition:"),
};
pub const SEAL: PipelineMode = PipelineMode {
    name: "seal",
    block_label: Some("seal"),
    use_layout: false,
    prompt: Some("Seal Recognition:"),
};
pub const CHART: PipelineMode = PipelineMode {
    name: "chart",
    block_label: Some("chart"),
    use_layout: false,
    prompt: Some("Chart to Table:"),
};

pub const MODES_BY_NAME: [PipelineMode; 6] = [DOC, TABLE, TEXT, FORMULA, SEAL, CHART];

/// Served model-alias prefix; the six names are `<prefix>-<mode>`.
pub const DEFAULT_MODEL_PREFIX: &str = "minicpm-ocr";

/// Return the six supported model aliases in mode order.
pub fn model_aliases(prefix: &str) -> Vec<(String, PipelineMode)> {
    MODES_BY_NAME
        .iter()
        .map(|mode| (format!("{prefix}-{}", mode.name), *mode))
        .collect()
}

/// Return the default model alias, `<prefix>-doc`.
pub fn default_model_alias(prefix: &str) -> String {
    format!("{prefix}-doc")
}

/// Resolve the pipeline mode for a model name / explicit override.
///
/// `override` wins over model-name inference. An empty `model_name` defaults
/// to doc mode. Unknown values produce the same messages as Python.
pub fn resolve_pipeline_mode(
    model_name: Option<&str>,
    override_name: Option<&str>,
    prefix: &str,
) -> Result<PipelineMode> {
    if let Some(override_value) = override_name
        && !override_value.is_empty()
    {
        let name = override_value.trim().to_lowercase();
        if let Some(mode) = MODES_BY_NAME.iter().find(|mode| mode.name == name) {
            return Ok(*mode);
        }
        let mut names: Vec<&str> = MODES_BY_NAME.iter().map(|mode| mode.name).collect();
        names.sort_unstable();
        return Err(Error::value(format!(
            "Unknown pipeline mode {}; expected one of {}",
            repr_str(override_value),
            repr_list(&names)
        )));
    }
    match model_name {
        None => Ok(DOC),
        Some(name) if name.trim().is_empty() => Ok(DOC),
        Some(name) => {
            let aliases = model_aliases(prefix);
            let trimmed = name.trim();
            if let Some((_, mode)) = aliases.iter().find(|(alias, _)| alias == trimmed) {
                return Ok(*mode);
            }
            let list = aliases
                .iter()
                .map(|(alias, _)| alias.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Err(Error::value(format!(
                "Unknown model {}; supported models: {list}",
                repr_str(name)
            )))
        }
    }
}

/// Resolve a model alias, falling back to doc for non-alias names.
///
/// Library callers may point the client at gateways with their own model
/// naming; the HTTP layer still enforces the six-alias contract.
pub fn resolve_model_or_doc(model_name: Option<&str>) -> PipelineMode {
    resolve_pipeline_mode(model_name, None, DEFAULT_MODEL_PREFIX).unwrap_or(DOC)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_and_override() {
        assert_eq!(
            resolve_pipeline_mode(Some("minicpm-ocr-table"), None, DEFAULT_MODEL_PREFIX).unwrap(),
            TABLE
        );
        assert_eq!(
            resolve_pipeline_mode(Some("minicpm-ocr-doc"), Some("chart"), DEFAULT_MODEL_PREFIX)
                .unwrap(),
            CHART
        );
        assert!(
            resolve_pipeline_mode(Some("other"), None, DEFAULT_MODEL_PREFIX)
                .unwrap_err()
                .is_value()
        );
        assert_eq!(resolve_model_or_doc(Some("gateway-model")), DOC);
    }
}
