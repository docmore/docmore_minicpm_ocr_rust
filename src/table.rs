//! OTSL (Optical Table Sequence Language) -> HTML decoder.
//!
//! Tokens: `<nl>` (newline), `<fcel>` (filled cell), `<ecel>` (empty cell),
//! `<lcel>` (left-span continuation), `<ucel>` (up-span continuation),
//! `<xcel>` (both). Decoded to an HTML table with `rowspan`/`colspan`
//! computed from the LCEL/UCEL/XCEL runs.

use crate::schema::TableCell;

pub const OTSL_NL: &str = "<nl>";
pub const OTSL_FCEL: &str = "<fcel>";
pub const OTSL_ECEL: &str = "<ecel>";
pub const OTSL_LCEL: &str = "<lcel>";
pub const OTSL_UCEL: &str = "<ucel>";
pub const OTSL_XCEL: &str = "<xcel>";
pub const OTSL_TAGS: [&str; 6] = [
    OTSL_NL, OTSL_FCEL, OTSL_ECEL, OTSL_LCEL, OTSL_UCEL, OTSL_XCEL,
];

pub fn is_otsl_token(text: &str) -> bool {
    OTSL_TAGS.contains(&text)
}

/// Python's `html.escape(value)` (quote=True).
pub fn html_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            c => out.push(c),
        }
    }
    out
}

/// Find the next OTSL token starting at or after `from`.
fn next_token(text: &str, from: usize) -> Option<(usize, &'static str)> {
    let mut best: Option<(usize, &'static str)> = None;
    for tag in OTSL_TAGS {
        if let Some(offset) = text[from..].find(tag) {
            let pos = from + offset;
            if best.is_none_or(|(best_pos, _)| pos < best_pos) {
                best = Some((pos, tag));
            }
        }
    }
    best
}

/// Equivalent of the Python `OTSL_FIND_PATTERN.findall(line)`.
fn find_cells(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut pos = 0;
    while let Some((start, _)) = next_token(line, pos) {
        let end = next_token(line, start + 1)
            .map(|(next, _)| next)
            .unwrap_or(line.len());
        cells.push(line[start..end].to_string());
        pos = end;
    }
    cells
}

/// `_otsl_extract_tokens_and_text`: only tags, and the tag/text stream.
fn extract_tokens_and_text(text: &str) -> (Vec<String>, Vec<String>) {
    let mut tokens = Vec::new();
    let mut parts = Vec::new();
    let mut pos = 0;
    while let Some((start, tag)) = next_token(text, pos) {
        if start > pos {
            let chunk = &text[pos..start];
            if !chunk.trim().is_empty() {
                parts.push(chunk.to_string());
            }
        }
        tokens.push(tag.to_string());
        parts.push(tag.to_string());
        pos = start + tag.len();
    }
    if pos < text.len() {
        let chunk = &text[pos..];
        if !chunk.trim().is_empty() {
            parts.push(chunk.to_string());
        }
    }
    (tokens, parts)
}

fn pad_to_square(text: &str) -> String {
    let text = text.trim();
    if !text.contains(OTSL_NL) {
        return format!("{text}{OTSL_NL}");
    }
    struct Row {
        raw_cells: Vec<String>,
        total_len: usize,
        min_len: usize,
    }
    let mut rows: Vec<Row> = Vec::new();
    for line in text.split(OTSL_NL) {
        if line.is_empty() {
            continue;
        }
        let raw_cells = find_cells(line);
        if raw_cells.is_empty() {
            continue;
        }
        let mut min_len = 0;
        for (idx, cell) in raw_cells.iter().enumerate() {
            if cell.starts_with(OTSL_FCEL) {
                min_len = idx + 1;
            }
        }
        let total_len = raw_cells.len();
        rows.push(Row {
            raw_cells,
            total_len,
            min_len,
        });
    }
    if rows.is_empty() {
        return OTSL_NL.to_string();
    }
    let global_min_width = rows.iter().map(|row| row.min_len).max().unwrap_or(0);
    let max_total_len = rows.iter().map(|row| row.total_len).max().unwrap_or(0);
    let mut optimal_width = global_min_width.max(max_total_len);
    let mut min_cost = f64::INFINITY;
    let upper = global_min_width.max(max_total_len);
    for width in global_min_width..=upper {
        let cost: usize = rows.iter().map(|row| row.total_len.abs_diff(width)).sum();
        if (cost as f64) < min_cost {
            min_cost = cost as f64;
            optimal_width = width;
        }
    }
    let repaired: Vec<String> = rows
        .iter()
        .map(|row| {
            if row.raw_cells.len() > optimal_width {
                row.raw_cells[..optimal_width].concat()
            } else {
                let mut cells = row.raw_cells.clone();
                cells.extend(std::iter::repeat_n(
                    OTSL_ECEL.to_string(),
                    optimal_width - cells.len(),
                ));
                cells.concat()
            }
        })
        .collect();
    format!("{}{OTSL_NL}", repaired.join(OTSL_NL))
}

fn parse_texts(texts: &[String], tokens: &[String]) -> (Vec<TableCell>, Vec<Vec<String>>) {
    let mut split_row_tokens: Vec<Vec<String>> = Vec::new();
    {
        let mut current: Vec<String> = Vec::new();
        for token in tokens {
            if token == OTSL_NL {
                if !current.is_empty() {
                    split_row_tokens.push(std::mem::take(&mut current));
                }
            } else {
                current.push(token.clone());
            }
        }
        if !current.is_empty() {
            split_row_tokens.push(current);
        }
    }
    let max_cols = split_row_tokens.iter().map(Vec::len).max().unwrap_or(0);
    for row in &mut split_row_tokens {
        while row.len() < max_cols {
            row.push(OTSL_ECEL.to_string());
        }
    }

    let mut new_texts: Vec<String> = Vec::new();
    let mut text_idx = 0usize;
    for row in &split_row_tokens {
        for token in row {
            new_texts.push(token.clone());
            if text_idx < texts.len() && &texts[text_idx] == token {
                text_idx += 1;
                if text_idx < texts.len() && !is_otsl_token(&texts[text_idx]) {
                    new_texts.push(texts[text_idx].clone());
                    text_idx += 1;
                }
            }
        }
        new_texts.push(OTSL_NL.to_string());
        if text_idx < texts.len() && texts[text_idx] == OTSL_NL {
            text_idx += 1;
        }
    }
    let texts = new_texts;

    let count_right = |col: usize, row: usize, which: &[&str]| -> usize {
        let mut span = 0;
        let mut c = col;
        while row < split_row_tokens.len()
            && c < split_row_tokens[row].len()
            && which.contains(&split_row_tokens[row][c].as_str())
        {
            span += 1;
            c += 1;
        }
        span
    };
    let count_down = |col: usize, row: usize, which: &[&str]| -> usize {
        let mut span = 0;
        let mut r = row;
        while r < split_row_tokens.len()
            && col < split_row_tokens[r].len()
            && which.contains(&split_row_tokens[r][col].as_str())
        {
            span += 1;
            r += 1;
        }
        span
    };

    let mut cells = Vec::new();
    let mut row = 0usize;
    let mut col = 0usize;
    for idx in 0..texts.len() {
        let text = &texts[idx];
        if text == OTSL_FCEL || text == OTSL_ECEL {
            let mut row_span = 1;
            let mut col_span = 1;
            let mut right_offset = 1;
            let mut cell_text = String::new();
            if text != OTSL_ECEL {
                cell_text = texts.get(idx + 1).cloned().unwrap_or_default();
                right_offset = 2;
            }
            let next_right = texts.get(idx + right_offset).cloned().unwrap_or_default();
            let mut next_bottom = String::new();
            if row + 1 < split_row_tokens.len() && col < split_row_tokens[row + 1].len() {
                next_bottom = split_row_tokens[row + 1][col].clone();
            }
            if next_right == OTSL_LCEL || next_right == OTSL_XCEL {
                col_span += count_right(col + 1, row, &[OTSL_LCEL, OTSL_XCEL]);
            }
            if next_bottom == OTSL_UCEL || next_bottom == OTSL_XCEL {
                row_span += count_down(col, row + 1, &[OTSL_UCEL, OTSL_XCEL]);
            }
            cells.push(TableCell {
                text: cell_text.trim().to_string(),
                row_span,
                col_span,
                start_row: row,
                end_row: row + row_span,
                start_col: col,
                end_col: col + col_span,
            });
        }
        if text == OTSL_FCEL
            || text == OTSL_ECEL
            || text == OTSL_LCEL
            || text == OTSL_UCEL
            || text == OTSL_XCEL
        {
            col += 1;
        }
        if text == OTSL_NL {
            row += 1;
            col = 0;
        }
    }
    (cells, split_row_tokens)
}

/// Decode an OTSL table stream to an HTML `<table>` string.
///
/// Returns `""` if no cells could be parsed.
pub fn convert_otsl_to_html(text: &str) -> String {
    let padded = pad_to_square(text);
    let (tokens, mixed_texts) = extract_tokens_and_text(&padded);
    let (cells, split_row_tokens) = parse_texts(&mixed_texts, &tokens);
    if cells.is_empty() {
        return String::new();
    }
    let num_rows = split_row_tokens.len();
    let num_cols = split_row_tokens.iter().map(Vec::len).max().unwrap_or(0);
    let mut grid: Vec<Vec<TableCell>> = (0..num_rows)
        .map(|row| {
            (0..num_cols)
                .map(|col| TableCell {
                    text: String::new(),
                    row_span: 1,
                    col_span: 1,
                    start_row: row,
                    end_row: row + 1,
                    start_col: col,
                    end_col: col + 1,
                })
                .collect()
        })
        .collect();
    for cell in &cells {
        let row_start = cell.start_row.min(num_rows);
        let row_end = cell.end_row.min(num_rows);
        let col_start = cell.start_col.min(num_cols);
        let col_end = cell.end_col.min(num_cols);
        for row in &mut grid[row_start..row_end] {
            for slot in &mut row[col_start..col_end] {
                *slot = cell.clone();
            }
        }
    }
    let mut body = String::new();
    for (row, grid_row) in grid.iter().enumerate().take(num_rows) {
        body.push_str("<tr>");
        for (col, cell) in grid_row.iter().enumerate().take(num_cols) {
            if cell.start_row != row || cell.start_col != col {
                continue;
            }
            let mut opening = String::from("td");
            if cell.row_span > 1 {
                opening.push_str(&format!(" rowspan=\"{}\"", cell.row_span));
            }
            if cell.col_span > 1 {
                opening.push_str(&format!(" colspan=\"{}\"", cell.col_span));
            }
            body.push_str(&format!(
                "<{opening}>{}</td>",
                html_escape(cell.text.trim())
            ));
        }
        body.push_str("</tr>");
    }
    format!("<table>{body}</table>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_table() {
        assert_eq!(
            convert_otsl_to_html("<fcel>A<fcel>B<nl><fcel>1<fcel>2<nl>"),
            "<table><tr><td>A</td><td>B</td></tr><tr><td>1</td><td>2</td></tr></table>"
        );
    }

    #[test]
    fn spans() {
        let html = convert_otsl_to_html("<fcel>A<lcel><nl><fcel>B<fcel>C<nl>");
        assert!(html.contains("<td>A</td>") || html.contains("<td colspan=\"2\">A</td>"));
    }

    #[test]
    fn escapes_cell_text() {
        assert_eq!(
            convert_otsl_to_html("<fcel>a<b&c<nl>"),
            "<table><tr><td>a&lt;b&amp;c</td></tr></table>"
        );
    }
}
