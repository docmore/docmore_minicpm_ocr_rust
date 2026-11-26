//! Prompts and layout-label routing for the MiniCPM-OCR engine.

pub const SYSTEM_PROMPT: &str = "";

/// Upstream task -> prompt.
pub const TASK_PROMPTS_TEXT: &str = "Text Recognition:";
pub const TASK_PROMPTS_TABLE: &str = "Table Recognition:";
pub const TASK_PROMPTS_FORMULA: &str = "Formula Recognition:";
pub const TASK_PROMPTS_INLINE_FORMULA: &str = "Text Recognition:";
pub const TASK_PROMPTS_SEAL: &str = "Seal Recognition:";
pub const TASK_PROMPTS_CHART: &str = "Chart to Table:";

pub const TEXT_LABELS: &[&str] = &[
    "abstract",
    "algorithm",
    "content",
    "doc_title",
    "figure_title",
    "formula_number",
    "paragraph_title",
    "reference_content",
    "text",
    "vertical_text",
    "vision_footnote",
];
pub const ABANDON_LABEL_LIST: &[&str] = &[
    "aside_text",
    "footnote",
    "footer",
    "header",
    "number",
    "reference",
];
pub const IMAGE_LABELS: &[&str] = &["image", "header_image", "footer_image"];

/// Return the task type for a layout label; unknown labels fall back to text.
pub fn task_for_label(label: &str) -> &'static str {
    match label {
        "abstract" | "algorithm" | "content" | "doc_title" | "figure_title" | "formula_number"
        | "paragraph_title" | "reference_content" | "text" | "vertical_text"
        | "vision_footnote" => "text",
        "table" => "table",
        "display_formula" => "formula",
        "inline_formula" => "inline_formula",
        "seal" => "seal",
        "chart" => "chart",
        "image" | "header_image" | "footer_image" => "skip",
        "aside_text" | "footnote" | "footer" | "header" | "number" | "reference" => "abandon",
        _ => "text",
    }
}

/// Infer the task type from an explicit prompt override.
pub fn task_for_prompt(prompt: &str) -> &'static str {
    match prompt {
        "Table Recognition:" => "table",
        "Chart to Table:" => "chart",
        "Formula Recognition:" => "formula",
        "Seal Recognition:" => "seal",
        _ => "text",
    }
}

/// Prompt text for a task type.
pub fn prompt_for_task(task: &str) -> &'static str {
    match task {
        "table" => TASK_PROMPTS_TABLE,
        "formula" => TASK_PROMPTS_FORMULA,
        "inline_formula" => TASK_PROMPTS_INLINE_FORMULA,
        "seal" => TASK_PROMPTS_SEAL,
        "chart" => TASK_PROMPTS_CHART,
        _ => TASK_PROMPTS_TEXT,
    }
}

/// Return the task prompt for a layout label, or `None` when the region is not
/// sent to the model (image asset / abandoned label / disabled task).
pub fn prompt_for_label(
    label: &str,
    include_headers_footers: bool,
    use_seal_recognition: bool,
    use_chart_recognition: bool,
) -> Option<&'static str> {
    let mut task = task_for_label(label);
    if task == "skip" {
        return None;
    }
    if task == "abandon" {
        if !include_headers_footers {
            return None;
        }
        task = "text";
    }
    if task == "seal" && !use_seal_recognition {
        return None;
    }
    if task == "chart" && !use_chart_recognition {
        return None;
    }
    Some(prompt_for_task(task))
}

pub fn is_image_label(label: &str) -> bool {
    IMAGE_LABELS.contains(&label)
}

pub fn is_abandon_label(label: &str) -> bool {
    ABANDON_LABEL_LIST.contains(&label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routing() {
        assert_eq!(
            prompt_for_label("text", false, true, true),
            Some("Text Recognition:")
        );
        assert_eq!(prompt_for_label("image", true, true, true), None);
        assert_eq!(prompt_for_label("header", false, true, true), None);
        assert_eq!(
            prompt_for_label("header", true, true, true),
            Some("Text Recognition:")
        );
        assert_eq!(prompt_for_label("seal", false, false, true), None);
        assert_eq!(prompt_for_label("chart", false, true, false), None);
    }
}
