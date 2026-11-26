//! CPython-compatible JSON error reporting for request bodies.
//!
//! FastAPI parses bodies with `json.loads` and reports a `json_invalid`
//! validation error carrying CPython's `JSONDecodeError.pos` and `.msg`.
//! `serde_json` reports different messages and positions, so this scanner
//! reproduces the CPython positions for the bodies serde rejects.

/// One CPython-style JSON decode error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonError {
    /// Character offset (`json.JSONDecodeError.pos`).
    pub pos: usize,
    /// `json.JSONDecodeError.msg`.
    pub msg: &'static str,
}

const EXPECTING_VALUE: &str = "Expecting value";
const EXPECTING_PROPERTY: &str = "Expecting property name enclosed in double quotes";
const EXPECTING_COLON: &str = "Expecting ':' delimiter";
const EXPECTING_COMMA: &str = "Expecting ',' delimiter";
const EXTRA_DATA: &str = "Extra data";
const UNTERMINATED_STRING: &str = "Unterminated string starting at";
const INVALID_ESCAPE: &str = "Invalid \\escape";
const INVALID_UNICODE_ESCAPE: &str = "Invalid \\uXXXX escape";
const INVALID_CONTROL: &str = "Invalid control character at";

struct Parser {
    chars: Vec<char>,
    index: usize,
}

impl Parser {
    fn new(text: &str) -> Self {
        Self {
            chars: text.chars().collect(),
            index: 0,
        }
    }

    fn len(&self) -> usize {
        self.chars.len()
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.index).copied()
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.index += 1;
        }
    }

    fn error(&self, pos: usize, msg: &'static str) -> JsonError {
        JsonError { pos, msg }
    }

    fn document(&mut self) -> Result<(), JsonError> {
        self.skip_whitespace();
        self.value()?;
        self.skip_whitespace();
        if self.index < self.len() {
            return Err(self.error(self.index, EXTRA_DATA));
        }
        Ok(())
    }

    fn value(&mut self) -> Result<(), JsonError> {
        self.skip_whitespace();
        let Some(ch) = self.peek() else {
            return Err(self.error(self.len(), EXPECTING_VALUE));
        };
        match ch {
            '{' => self.object(),
            '[' => self.array(),
            '"' => self.string().map(|_| ()),
            't' => self.literal("true"),
            'f' => self.literal("false"),
            'n' => self.literal("null"),
            '-' | '0'..='9' => {
                let start = self.index;
                if self.number() {
                    Ok(())
                } else {
                    Err(self.error(start, EXPECTING_VALUE))
                }
            }
            _ => Err(self.error(self.index, EXPECTING_VALUE)),
        }
    }

    fn literal(&mut self, word: &str) -> Result<(), JsonError> {
        let start = self.index;
        for expected in word.chars() {
            if self.peek() != Some(expected) {
                return Err(self.error(start, EXPECTING_VALUE));
            }
            self.index += 1;
        }
        Ok(())
    }

    /// Consume a JSON number prefix (CPython's `NUMBER_RE`).
    fn number(&mut self) -> bool {
        let start = self.index;
        if self.peek() == Some('-') {
            self.index += 1;
        }
        match self.peek() {
            Some('0') => self.index += 1,
            Some('1'..='9') => {
                while matches!(self.peek(), Some('0'..='9')) {
                    self.index += 1;
                }
            }
            _ => {
                self.index = start;
                return false;
            }
        }
        if self.peek() == Some('.') {
            let saved = self.index;
            self.index += 1;
            if matches!(self.peek(), Some('0'..='9')) {
                while matches!(self.peek(), Some('0'..='9')) {
                    self.index += 1;
                }
            } else {
                self.index = saved;
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            let saved = self.index;
            self.index += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.index += 1;
            }
            if matches!(self.peek(), Some('0'..='9')) {
                while matches!(self.peek(), Some('0'..='9')) {
                    self.index += 1;
                }
            } else {
                self.index = saved;
            }
        }
        true
    }

    fn string(&mut self) -> Result<(), JsonError> {
        let start = self.index;
        self.index += 1; // opening quote
        loop {
            let Some(ch) = self.peek() else {
                return Err(self.error(start, UNTERMINATED_STRING));
            };
            match ch {
                '"' => {
                    self.index += 1;
                    return Ok(());
                }
                '\\' => {
                    let escape = self.index;
                    self.index += 1;
                    let Some(kind) = self.peek() else {
                        return Err(self.error(start, UNTERMINATED_STRING));
                    };
                    match kind {
                        '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't' => self.index += 1,
                        'u' => {
                            let digit_start = self.index + 1;
                            if digit_start + 4 > self.len()
                                || !self.chars[digit_start..digit_start + 4]
                                    .iter()
                                    .all(char::is_ascii_hexdigit)
                            {
                                // CPython points at the `u`.
                                return Err(self.error(escape + 1, INVALID_UNICODE_ESCAPE));
                            }
                            self.index = digit_start + 4;
                        }
                        _ => return Err(self.error(escape, INVALID_ESCAPE)),
                    }
                }
                ch if (ch as u32) < 0x20 => {
                    return Err(self.error(self.index, INVALID_CONTROL));
                }
                _ => self.index += 1,
            }
        }
    }

    fn object(&mut self) -> Result<(), JsonError> {
        self.index += 1; // '{'
        self.skip_whitespace();
        if self.peek() == Some('}') {
            self.index += 1;
            return Ok(());
        }
        if self.peek() != Some('"') {
            let pos = if self.index >= self.len() {
                self.len()
            } else {
                self.index
            };
            return Err(self.error(pos, EXPECTING_PROPERTY));
        }
        loop {
            self.string()?;
            self.skip_whitespace();
            if self.peek() != Some(':') {
                let pos = if self.index >= self.len() {
                    self.len()
                } else {
                    self.index
                };
                return Err(self.error(pos, EXPECTING_COLON));
            }
            self.index += 1;
            self.value()?;
            self.skip_whitespace();
            match self.peek() {
                None => return Err(self.error(self.len(), EXPECTING_COMMA)),
                Some('}') => {
                    self.index += 1;
                    return Ok(());
                }
                Some(',') => {
                    self.index += 1;
                    self.skip_whitespace();
                    if self.peek() != Some('"') {
                        let pos = if self.index >= self.len() {
                            self.len()
                        } else {
                            self.index
                        };
                        return Err(self.error(pos, EXPECTING_PROPERTY));
                    }
                }
                Some(_) => return Err(self.error(self.index, EXPECTING_COMMA)),
            }
        }
    }

    fn array(&mut self) -> Result<(), JsonError> {
        self.index += 1; // '['
        self.skip_whitespace();
        if self.peek() == Some(']') {
            self.index += 1;
            return Ok(());
        }
        loop {
            self.value()?;
            self.skip_whitespace();
            match self.peek() {
                None => return Err(self.error(self.len(), EXPECTING_COMMA)),
                Some(']') => {
                    self.index += 1;
                    return Ok(());
                }
                Some(',') => {
                    self.index += 1;
                    self.skip_whitespace();
                }
                Some(_) => return Err(self.error(self.index, EXPECTING_COMMA)),
            }
        }
    }
}

/// First CPython JSON decode error in `body`, when Python would reject it.
pub fn first_error(body: &[u8]) -> Option<JsonError> {
    let text = std::str::from_utf8(body).ok()?;
    let mut parser = Parser::new(text);
    parser.document().err()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(body: &str, pos: usize, msg: &str) {
        let error = first_error(body.as_bytes()).expect("expected an error");
        assert_eq!((error.pos, error.msg), (pos, msg), "body {body:?}");
    }

    #[test]
    fn matches_cpython_positions() {
        check("{not json", 1, EXPECTING_PROPERTY);
        check("{", 1, EXPECTING_PROPERTY);
        check("[", 1, EXPECTING_VALUE);
        check("{\"a\":", 5, EXPECTING_VALUE);
        check("{\"a\"", 4, EXPECTING_COLON);
        check("[1", 2, EXPECTING_COMMA);
        check("{\"a\":1", 6, EXPECTING_COMMA);
        check("{\"a\":1,}", 7, EXPECTING_PROPERTY);
        check("[1,]", 3, EXPECTING_VALUE);
        check("tru", 0, EXPECTING_VALUE);
        check("true x", 5, EXTRA_DATA);
        check("{\"a\" 1}", 5, EXPECTING_COLON);
        check("{\"a\":1 \"b\":2}", 7, EXPECTING_COMMA);
        check("\"abc", 0, UNTERMINATED_STRING);
        check("\"a\nb\"", 2, INVALID_CONTROL);
        check("01", 1, EXTRA_DATA);
        check("[1 2]", 3, EXPECTING_COMMA);
        check("{\"a\":[1,2}", 9, EXPECTING_COMMA);
        check("{\"a\":{\"b\":}}", 10, EXPECTING_VALUE);
        check("", 0, EXPECTING_VALUE);
        check(" ", 1, EXPECTING_VALUE);
        check("\"\\q\"", 1, INVALID_ESCAPE);
        check("\"\\u12\"", 2, INVALID_UNICODE_ESCAPE);
        check("{\"a\":\"\\q\"}", 6, INVALID_ESCAPE);
    }

    #[test]
    fn accepts_valid_documents() {
        assert!(first_error(b"{}").is_none());
        assert!(first_error(b"[  ]").is_none());
        assert!(first_error(b"{\"a\": 1, \"b\": [true, null, -1.5e3]}").is_none());
    }
}
