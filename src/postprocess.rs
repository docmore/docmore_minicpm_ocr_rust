//! Post-processing for MiniCPM-OCR region outputs.

use regex::Regex;
use std::sync::LazyLock;

use crate::table::convert_otsl_to_html;
use crate::table::html_escape;

static OTSL_TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<(?:fcel|ecel|lcel|ucel|xcel|nl)>").expect("valid OTSL token regex")
});
static OTSL_WRAPPER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</?otsl[^>]*>").expect("valid OTSL wrapper regex"));
static TABLE_TAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<table\b").expect("valid table tag regex"));
static CODE_FENCE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)^```[^\n]*\n(.*?)\n?```$").expect("valid code fence regex"));
static PIPE_SEPARATOR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^:?-{3,}:?$").expect("valid pipe separator regex"));

const FORMULA_WRAPPERS: [(&str, &str); 4] =
    [("$$", "$$"), ("\\[", "\\]"), ("\\(", "\\)"), ("$", "$")];
const FORMULA_ENVIRONMENTS: [&str; 4] = ["equation", "equation*", "displaymath", "math"];

/// Remove a single wrapping Markdown code fence.
pub fn strip_code_fence(text: &str) -> String {
    let stripped = text.trim();
    if let Some(captures) = CODE_FENCE_RE.captures(stripped) {
        return captures
            .get(1)
            .map(|m| m.as_str().trim().to_string())
            .unwrap_or_default();
    }
    stripped.to_string()
}

/// Normalize plain-text OCR output: LF newlines, no outer whitespace.
pub fn normalize_text(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    strip_code_fence(&normalized).trim().to_string()
}

/// Return bare LaTeX (`\[...\]` / `$$...$$` / `$...$` removed).
pub fn strip_formula_delimiters(raw: &str) -> String {
    let mut text = strip_code_fence(raw.trim());
    for environment in FORMULA_ENVIRONMENTS {
        let begin = format!("\\begin{{{environment}}}");
        let end = format!("\\end{{{environment}}}");
        if text.starts_with(&begin) && text.ends_with(&end) && text.len() >= begin.len() + end.len()
        {
            text = text[begin.len()..text.len() - end.len()].trim().to_string();
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        for (opening, closing) in FORMULA_WRAPPERS {
            if text.len() >= opening.len() + closing.len()
                && text.starts_with(opening)
                && text.ends_with(closing)
            {
                text = text[opening.len()..text.len() - closing.len()]
                    .trim()
                    .to_string();
                changed = true;
            }
        }
    }
    text
}

fn pipe_table_to_html(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let rows: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| line.contains('|'))
        .collect();
    if rows.len() < 2 {
        return String::new();
    }
    let mut parsed: Vec<Vec<String>> = Vec::new();
    for line in rows {
        let trimmed = line.trim_matches('|');
        let cells: Vec<String> = trimmed
            .split('|')
            .map(|cell| cell.trim().to_string())
            .collect();
        if cells.iter().all(|cell| PIPE_SEPARATOR_RE.is_match(cell)) {
            continue;
        }
        parsed.push(cells);
    }
    if parsed.len() < 2 {
        return String::new();
    }
    let width = parsed[0].len();
    if parsed.iter().any(|row| row.len() != width) {
        return String::new();
    }
    let mut body = String::new();
    for row in parsed {
        body.push_str("<tr>");
        for cell in row {
            body.push_str(&format!("<td>{}</td>", html_escape(&cell)));
        }
        body.push_str("</tr>");
    }
    format!("<table>{body}</table>")
}

/// Convert a table/chart recognition result to an HTML `<table>`.
pub fn html_table_from_raw(raw: &str) -> String {
    let mut text = strip_code_fence(raw.trim());
    text = OTSL_WRAPPER_RE.replace_all(&text, "").trim().to_string();
    if TABLE_TAG_RE.is_match(&text) {
        return text;
    }
    if OTSL_TOKEN_RE.is_match(&text) {
        let table_html = convert_otsl_to_html(&text);
        if !table_html.is_empty() {
            return table_html;
        }
    }
    let pipe_html = pipe_table_to_html(&text);
    if !pipe_html.is_empty() {
        return pipe_html;
    }
    normalize_text(&text)
}

/// Normalize one region's raw model output for `chunks[].content`.
pub fn normalize_region_content(label: &str, task: &str, raw: &str) -> String {
    let _ = label;
    match task {
        "table" | "chart" => html_table_from_raw(raw),
        "formula" | "inline_formula" => strip_formula_delimiters(raw),
        _ => normalize_text(raw),
    }
}

fn single_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Turn single newlines into paragraph breaks (Python `(?<!\n)\n(?!\n)`).
fn paragraph(text: &str) -> String {
    let trimmed = text.trim();
    let bytes = trimmed.as_bytes();
    let mut out = String::with_capacity(trimmed.len());
    for (idx, ch) in trimmed.char_indices() {
        if ch == '\n' {
            let prev_newline = idx > 0 && bytes[idx - 1] == b'\n';
            let next_newline = idx + 1 < bytes.len() && bytes[idx + 1] == b'\n';
            if !prev_newline && !next_newline {
                out.push_str("\n\n");
                continue;
            }
        }
        out.push(ch);
    }
    out
}

/// Render one region's normalized content to its Markdown form.
pub fn format_markdown_block(label: &str, content: &str) -> String {
    let content = content.trim();
    if content.is_empty() {
        return String::new();
    }
    match label {
        "doc_title" => format!("# {}", single_line(content)),
        "paragraph_title" => format!("## {}", single_line(content)),
        "display_formula" => format!("$$\n{content}\n$$"),
        "inline_formula" => format!("${}$", single_line(content)),
        "table" | "chart" => content.to_string(),
        "image" => content.to_string(),
        _ => paragraph(content),
    }
}

/// Stable asset filename for a picture region (page-index keeps pages apart).
pub fn image_filename(label: &str, bbox: [i32; 4], page_index: Option<usize>) -> String {
    let [x1, y1, x2, y2] = bbox;
    let name = format!("img_in_{label}_box_{x1}_{y1}_{x2}_{y2}.png");
    match page_index {
        None => format!("imgs/{name}"),
        Some(index) => format!("imgs/page_{:04}/{name}", index + 1),
    }
}

/// Markdown image link for a picture region.
pub fn image_markdown(label: &str, bbox: [i32; 4], page_index: Option<usize>) -> String {
    format!("![]({})", image_filename(label, bbox, page_index))
}

/// Collapse runs of blank lines and strip trailing whitespace (LF only).
pub fn prettify_markdown(text: &str) -> String {
    static TRAILING_WS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[ \t]+\n").expect("valid trailing whitespace regex"));
    static MANY_NEWLINES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\n{3,}").expect("valid newline-run regex"));
    let text = TRAILING_WS.replace_all(text, "\n");
    let text = MANY_NEWLINES.replace_all(&text, "\n\n");
    if text.trim().is_empty() {
        return String::new();
    }
    format!("{}\n", text.trim_matches('\n'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postprocess_examples() {
        assert_eq!(
            html_table_from_raw("<otsl><fcel>姓名<fcel>年龄<nl><fcel>张三<fcel>28<nl></otsl>"),
            "<table><tr><td>姓名</td><td>年龄</td></tr><tr><td>张三</td><td>28</td></tr></table>"
        );
        assert_eq!(
            html_table_from_raw("<fcel>A<fcel>B<nl><fcel>1<fcel>2<nl>"),
            "<table><tr><td>A</td><td>B</td></tr><tr><td>1</td><td>2</td></tr></table>"
        );
        assert_eq!(
            html_table_from_raw("<table><tr><td>A</td></tr></table>"),
            "<table><tr><td>A</td></tr></table>"
        );
        assert_eq!(
            html_table_from_raw("姓名 | 年龄\n--- | ---\n张三 | 28"),
            "<table><tr><td>姓名</td><td>年龄</td></tr><tr><td>张三</td><td>28</td></tr></table>"
        );
    }

    #[test]
    fn formulas() {
        assert_eq!(strip_formula_delimiters("\\[\nE=mc^2\n\\]"), "E=mc^2");
        assert_eq!(strip_formula_delimiters("$$E=mc^2$$"), "E=mc^2");
        assert_eq!(strip_formula_delimiters("\\(x^{2}\\)"), "x^{2}");
        assert_eq!(strip_formula_delimiters("$x$"), "x");
        assert_eq!(
            strip_formula_delimiters("```latex\n\\frac{1}{2}\n```"),
            "\\frac{1}{2}"
        );
        assert_eq!(
            strip_formula_delimiters("\\begin{equation}\\alpha\\end{equation}"),
            "\\alpha"
        );
    }

    #[test]
    fn markdown_blocks() {
        assert_eq!(
            format_markdown_block("doc_title", " Annual Report "),
            "# Annual Report"
        );
        assert_eq!(
            format_markdown_block("paragraph_title", "1. Intro"),
            "## 1. Intro"
        );
        assert_eq!(
            format_markdown_block("display_formula", "E=mc^2"),
            "$$\nE=mc^2\n$$"
        );
        assert_eq!(format_markdown_block("inline_formula", "x^2"), "$x^2$");
        assert_eq!(
            format_markdown_block("text", "line1\nline2"),
            "line1\n\nline2"
        );
        assert_eq!(
            format_markdown_block("text", "para1\n\npara2"),
            "para1\n\npara2"
        );
    }

    #[test]
    fn image_names() {
        assert_eq!(
            image_filename("image", [10, 20, 30, 40], None),
            "imgs/img_in_image_box_10_20_30_40.png"
        );
        assert_eq!(
            image_filename("image", [10, 20, 30, 40], Some(0)),
            "imgs/page_0001/img_in_image_box_10_20_30_40.png"
        );
    }
}
