//! Degenerate-repetition detection for MiniCPM-OCR completions.

/// Detect degenerate single-token repetition in a generation.
///
/// Shorter sequences require more repeats: `max_repeats =
/// base_max_repeats * (1 + scaling_factor / seq_len)`.
pub fn detect_repeat_token(
    predicted_tokens: &str,
    base_max_repeats: u32,
    window_size: usize,
    scaling_factor: f64,
) -> bool {
    let chars: Vec<char> = predicted_tokens.chars().collect();
    let start = chars.len().saturating_sub(window_size);
    let text: String = chars[start..].iter().collect();
    let seq_len = text.chars().count();
    if seq_len == 0 {
        return false;
    }
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let stream: Vec<String> = if tokens.is_empty() {
        text.chars().map(|ch| ch.to_string()).collect()
    } else {
        tokens.into_iter().map(ToString::to_string).collect()
    };
    if stream.len() < 2 {
        return false;
    }
    let max_repeats = (base_max_repeats as f64 * (1.0 + scaling_factor / seq_len as f64)) as usize;
    let last = stream.last().expect("stream is non-empty");
    let mut count = 0usize;
    for token in stream.iter().rev() {
        if token == last {
            count += 1;
        } else {
            break;
        }
    }
    count >= max_repeats
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_runs() {
        assert!(!detect_repeat_token("", 4, 500, 3.0));
        assert!(!detect_repeat_token("hello world", 4, 500, 3.0));
        assert!(detect_repeat_token("a a a a a a a a", 4, 500, 3.0));
    }
}
