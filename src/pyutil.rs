//! Small helpers that reproduce Python's text formatting where it is
//! observable (error messages, JSON, Markdown).

/// Python `repr()` for a string: single quotes unless the text contains a
/// single quote and no double quote, with backslash escapes.
pub fn repr_str(value: &str) -> String {
    let quote = if value.contains('\'') && !value.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(value.len() + 2);
    out.push(quote);
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Python `repr()` for a list of strings.
pub fn repr_list(values: &[&str]) -> String {
    let parts: Vec<String> = values.iter().map(|value| repr_str(value)).collect();
    format!("[{}]", parts.join(", "))
}

/// Format an `f64` like Python's `repr(float)` for the values this project
/// emits: integers keep a `.0`, other values use the shortest round-trip form.
pub fn float_repr(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-inf".to_string()
        } else {
            "inf".to_string()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        };
    }
    let mut text = format!("{value}");
    if !text.contains('.') && !text.contains('e') && !text.contains('E') {
        text.push_str(".0");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reprs() {
        assert_eq!(repr_str("doc"), "'doc'");
        assert_eq!(repr_str("a'b"), "\"a'b\"");
        assert_eq!(repr_list(&["a", "b"]), "['a', 'b']");
        assert_eq!(float_repr(1.0), "1.0");
        assert_eq!(float_repr(0.5), "0.5");
    }
}
